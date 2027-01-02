//! The effect judgment: a body's effect set is the join
//! of its own atoms and its callees' sets, taken to a fixpoint so recursion
//! ends. [`atoms`] is the second column of the effect table;
//! `tests/all/effects.rs` refuses to run if the two differ. The judgment sees a
//! call by callee name, an owned name born of a primitive or literal (an
//! allocation), a global place (module state), and a trap. For a call through
//! a function value the caller answers with the closed set of functions its
//! type may hold (`StoredFnEffects::every_source`). A lambda is a frame of its
//! own, and the body that builds it joins its set, because the value can run it.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet};

use vyrn_frontend::ast::{self, Capability, FnId, Type, TypeDecl};
use vyrn_frontend::declared::{Owned, Walk as Kind};
use vyrn_frontend::effects::{Handed, Kept};
use vyrn_frontend::floor;
use vyrn_frontend::own::{StateCall, StateCallees};

use vyrn_frontend::core::{
    rows, Arg, Body, BorrowKind, Made, NameInfo, Place, Rhs, St, Target, Val,
};
use vyrn_frontend::rules::{rule, DeclName, Hole, IntoHole, Rule};

/// The lattice's table lives in `vyrn_frontend::effects` because the
/// generation fence reads it mid-check and cannot see this crate.
pub use vyrn_frontend::effects::{
    atom, atoms, declared, Bounded, Call, Effect, Effects, Given, Mark, Part, Rows, Walked,
};

/// An instance that carries a capability of the floor's: its function, the
/// module that declares it, and its set.
pub(crate) type Reach = (FnId, Option<vyrn_frontend::ast::Name>, Effects);

/// The callee names with no effect of their own and no body to judge: a
/// builtin row without an atom, a sum or record constructor, and a `std/runtime/memory`
/// or `std/runtime` declaration. A resolver asks [`atom`] and its bodies first.
pub struct PureNames<'a> {
    decls: &'a HashMap<String, TypeDecl>,
    variants: HashSet<&'a str>,
}

impl<'a> PureNames<'a> {
    pub fn new(decls: &'a HashMap<String, TypeDecl>) -> Self {
        let variants = decls
            .values()
            .filter_map(|d| match &d.base {
                Type::Enum(vs) => Some(vs),
                _ => None,
            })
            .flat_map(|vs| vs.iter().map(|v| v.name.as_str()))
            .collect();
        PureNames { decls, variants }
    }

    pub fn contains(&self, name: &str) -> bool {
        vyrn_frontend::prelude::builtin(name).is_some()
            || vyrn_frontend::checker::reserved(name)
            || name.starts_with('@')
            || name.starts_with(vyrn_frontend::loader::RUNTIME_PREFIX)
            || self.variants.contains(name)
            || self.decls.contains_key(name)
    }
}

/// What a callee's name resolves to. The caller of [`judge`] resolves names;
/// the judgment resolves nothing.
#[derive(Debug, Clone)]
pub enum Callee<'a> {
    /// A builtin or host import with a known effect.
    Atom(Effects),
    /// User bodies, by index into the slice handed to [`judge`]: several for
    /// several instances, impls or function-value sources.
    Bodies(Cow<'a, [usize]>),
    /// The bodies a name dispatches to by protocol method or projection, a
    /// set any module that declares an impl may grow.
    Dispatched(Cow<'a, [usize]>),
    /// A builtin with no effect.
    Pure,
    /// A call through a function value whose closed set is empty, so the call
    /// cannot run. Judged as pure and tallied apart from [`Callee::Unknown`].
    Empty,
    /// A name the caller cannot attribute. Judged as pure and reported.
    Unknown,
}

/// The judgment's answer for a set of bodies.
#[derive(Debug)]
pub struct Judged<'a> {
    /// Per body, in the order given.
    pub effects: Vec<Effects>,
    /// `(body index, callee name, call line)` for every call nobody could
    /// attribute.
    pub unknown: Vec<(usize, vyrn_frontend::ast::Name, usize)>,
    /// The same, for every [`Callee::Empty`] call.
    pub empty: Vec<(usize, vyrn_frontend::ast::Name, usize)>,
    /// `(body index, callee name)` for every call through a function value
    /// that `through` answered with bodies.
    pub through: Vec<(usize, vyrn_frontend::ast::Name)>,
    /// Per body, what the judgment read of it.
    pub frames: &'a [&'a Walked],
    /// Per body, each call's index into `callees`.
    resolved: Vec<Vec<usize>>,
    /// Per body, each bounded function's index into `callees`, or its own bound.
    bounds: Vec<Vec<Result<usize, Effects>>>,
    /// Per body, the bodies a call into it may run, sorted.
    edges: Vec<Vec<usize>>,
    /// Per body, whether it can call itself.
    cyclic: Vec<bool>,
    /// Every callee the calls resolved to, once.
    callees: Vec<Callee<'a>>,
    /// Per callee, whether a call to it may store into any global.
    stores: Vec<bool>,
    /// Per body, its solved [`Fact`]: the globals it or a callee stores into
    /// and whether it opens, joined in the fixpoint `effects` comes from.
    solved: Vec<Fact>,
    /// Per body, the globals it may store into itself, waits left out.
    own_stores: Vec<BTreeSet<vyrn_frontend::ast::Name>>,
    /// Per body, whether it may still read each parameter once it waited.
    late: Vec<Vec<bool>>,
    /// Per frame, the places among its parameters that take a function of those it keeps a
    /// copy of.
    kept: Vec<Vec<usize>>,
    /// Every global declared `mut`, which a wait may store into.
    globals: &'a [&'a str],
    /// The globals that are constants: a use of one is no effect.
    constants: &'a HashSet<&'a str>,
    /// The frames a host import may call back.
    doors: &'a [usize],
    /// The globals those store into before they wait.
    restored: BTreeSet<vyrn_frontend::ast::Name>,
}

/// Where a judged frame comes from, for a refusal that names its lines.
pub struct Sources<'a> {
    /// The bodies of the first frames, in their order.
    pub bodies: &'a [&'a Body],
    /// Per frame, the module it is in, a served frame's included.
    pub files: &'a [&'a Option<vyrn_frontend::ast::Name>],
    /// Per frame, whether it is outside the program's own modules.
    pub foreign: &'a [bool],
    pub decls: &'a HashMap<String, TypeDecl>,
}

impl Sources<'_> {
    /// The line of the first of frame `j`'s own statements with the effect `e`.
    /// A use of one of `constants` is none.
    fn own_line(&self, j: usize, e: Effect, constants: &HashSet<&str>) -> Option<usize> {
        let b = self.bodies.get(j)?;
        if e == Effect::Unbounded {
            return crate::verdict::unbounded_loop(b).filter(|l| *l > 0);
        }
        let mut w = Walk::new(b, self.decls);
        let mut last = None;
        for (s, _) in rows(&b.stmts) {
            last = crate::verdict::line_of(s, b).or(last);
            w.stmt(s);
            if own_of(&w.out, constants).has(e) {
                return last;
            }
        }
        None
    }
}

/// Whether `f`, which takes no function, writes `await`. Where it takes one,
/// the function may be all it waits for, so nothing is said.
fn awaits(f: &ast::Function) -> bool {
    f.writes_await() && !f.params.iter().any(|p| matches!(p.ty, Type::Fn(..)))
}

/// The callee `n`, quoted as a sentence spells it.
fn named(n: &str) -> [Hole; 3] {
    let text = |s: &str| Hole::Text(s.to_string());
    let n = match n.starts_with('@') {
        true => text(vyrn_frontend::prelude::method_surface(n)),
        false => DeclName(n).hole(),
    };
    [text("`"), n, text("`")]
}

/// The line a lambda frame's name keys it by; `None` for any other frame.
fn lambda_line(name: &str) -> Option<usize> {
    let (_, at) = name.rsplit_once("@lambda:")?;
    at.split(':').next()?.parse().ok()
}

/// Where a frame runs, for [`Judged::wait_rules`].
#[derive(Debug, Clone, Copy)]
pub enum Waiting {
    /// A function, lambda, `test` or `bench` body: each waiting call is
    /// marked `await`.
    Body,
    /// A module-state initializer, which runs before `main`.
    Initializer,
}

impl Judged<'_> {
    /// Each callee name of body `i` with the globals a call to it may store
    /// into; a callee that stores into none is left out.
    pub fn state_callees(&self, i: usize) -> vyrn_frontend::own::StateRow {
        let mut out = vyrn_frontend::own::StateRow::new();
        for (c, k) in self.frames[i].calls.iter().zip(&self.resolved[i]) {
            if !self.stores[*k] {
                continue;
            }
            let all = || self.globals.iter().map(|g| (*g).into()).collect();
            let (gs, own): (BTreeSet<vyrn_frontend::ast::Name>, BTreeSet<_>) =
                match &self.callees[*k] {
                    Callee::Bodies(idx) | Callee::Dispatched(idx) => (
                        (idx.iter())
                            .flat_map(|j| self.solved[*j].1.iter().cloned())
                            .collect(),
                        (idx.iter())
                            .flat_map(|j| self.own_stores[*j].iter().cloned())
                            .collect(),
                    ),
                    Callee::Atom(a) if !stores_any(Some(*a)) && !a.has(Effect::Waits) => {
                        (self.restored.clone(), self.restored.clone())
                    }
                    _ => (all(), all()),
                };
            if gs.is_empty() {
                continue;
            }
            let held = self.held(*k);
            match out.iter_mut().find(|m| m.callee == c.callee) {
                // Two instances of one callee are two bodies, and the row answers for both.
                Some(m) => m.held = both_held(m.held.take(), held),
                None => out.push(StateCall {
                    callee: c.callee.clone(),
                    stores: gs.into_iter().collect(),
                    own: own.into_iter().collect(),
                    held,
                }),
            }
        }
        out
    }

    /// [`StateCall::held`] of the callee `k`.
    fn held(&self, k: usize) -> Option<Vec<(bool, bool)>> {
        let (Callee::Bodies(idx) | Callee::Dispatched(idx)) = &self.callees[k] else {
            return None;
        };
        // A body that marks no `await` ends before another task runs.
        (idx.iter().filter(|j| !self.late[**j].is_empty()))
            .map(|j| {
                let fns = self.frames[*j].held.iter().map(|h| h.function);
                Some(fns.zip(self.late[*j].iter().copied()).collect())
            })
            .reduce(both_held)
            .flatten()
    }

    /// Whether a call to the callee `k` may wait.
    fn waits(&self, k: usize) -> bool {
        match &self.callees[k] {
            Callee::Atom(a) => a.has(Effect::Waits),
            Callee::Bodies(idx) | Callee::Dispatched(idx) => {
                idx.iter().any(|j| self.effects[*j].has(Effect::Waits))
            }
            Callee::Pure | Callee::Empty | Callee::Unknown => false,
        }
    }

    /// Each function type a call waits through, normalized against `decls`: the
    /// waits bit of a `fn` type. A type waits when a function of its closed set
    /// waits, so a function that does not wait is a value of a waiting type too,
    /// and a call through the type finishes at its start.
    pub fn waiting_values(&self, decls: &HashMap<String, TypeDecl>) -> Vec<Type> {
        let mut out: Vec<Type> = Vec::new();
        for (f, ks) in self.frames.iter().zip(&self.resolved) {
            for (c, k) in f.calls.iter().zip(ks) {
                let Some(ty) = c.through.as_ref().filter(|_| self.waits(*k)) else {
                    continue;
                };
                let ty = vyrn_frontend::types::normalize_fn_sig(ty, decls);
                if !out.contains(&ty) {
                    out.push(ty);
                }
            }
        }
        out
    }

    /// The parameter frame `f` calls with no `await` where every call of `f` that waits is such
    /// a call through a function value, in `f` or in a lambda it builds; `None` where `f`
    /// waits by any other call, or by none.
    fn waits_inside(&self, f: usize) -> Option<&str> {
        let (calls, ks) = (&self.frames[f].calls, &self.resolved[f]);
        let mut param = None;
        for (c, _) in calls.iter().zip(ks).filter(|(_, k)| self.waits(**k)) {
            if c.mark != Mark::None || c.through.is_none() {
                return None;
            }
            param.get_or_insert(c.callee.as_str());
        }
        let built = self.frames[f].lambdas.iter().map(|d| f + d);
        for l in built.filter(|l| self.effects[*l].has(Effect::Waits)) {
            param.get_or_insert(self.waits_inside(l)?);
        }
        param
    }

    /// Whether call `c`, resolved to callee `k`, waits or not by a value: it
    /// runs through a function value, passes one into a body that opens
    /// ([`StateUse::opens`]), or runs a body that awaits such a call or is a
    /// member of an `any P`.
    fn waits_by_value(&self, c: &Call, k: usize) -> bool {
        let (Callee::Bodies(idx) | Callee::Dispatched(idx)) = &self.callees[k] else {
            return c.through.is_some();
        };
        c.through.is_some()
            || idx.iter().any(|j| {
                let f = self.frames[*j];
                c.passes && self.solved[*j].2
                    || vyrn_frontend::any::is_member(&f.name)
                    || f.calls.iter().any(|c| c.mark.awaits())
            })
    }

    /// Each call of frame `i`, run where `at` says, that breaks a waiting
    /// rule, with its line: a mark on a call that does not wait, and a waiting
    /// call without one or where nothing may wait. A fork waits when one of
    /// its branches does, and a branch has no mark of its own to break. A mark
    /// on a call that waits by a function value is kept where the value does
    /// not wait, because the call finishes at its start. So is one on a member
    /// of a bound, where the type does not wait.
    ///
    /// A frame outside the root's modules (`foreign`, per frame) that waits
    /// only by calls through a parameter with no `await` is refused at each
    /// call into it, mark or none, because no `await` there can help; its own
    /// calls are not refused.
    pub fn wait_rules<'s>(
        &'s self,
        i: usize,
        at: Waiting,
        foreign: &'s [bool],
    ) -> impl Iterator<Item = (usize, Rule)> + 's {
        let (calls, ks) = (&self.frames[i].calls, &self.resolved[i]);
        let inside = move |f: usize| foreign[f].then(|| self.waits_inside(f)).flatten();
        let copies_a_wait = move |line: usize| {
            let copies = |c: &Call| c.part.as_ref().is_some_and(|p| p.walk == Kind::Copy);
            let mut all = calls.iter().zip(ks);
            all.any(|(c, k)| c.line == line && copies(c) && self.waits(*k))
        };
        (0..calls.len()).filter_map(move |j| {
            let c = &calls[j];
            let callee = DeclName(crate::core::written_row(&c.callee));
            let waits = self.waits(ks[j]);
            let by_value = self.waits_by_value(c, ks[j]);
            if c.through.is_some() && c.mark == Mark::None && inside(i).is_some() {
                return None;
            }
            let into = match (&self.callees[ks[j]], c.mark) {
                (Callee::Bodies(idx), Mark::None | Mark::Await | Mark::AwaitBound) => {
                    idx.iter().find_map(|f| inside(*f))
                }
                _ => None,
            };
            if let (Some(param), Waiting::Body) = (into, at) {
                return Some((c.line, rule!(AwaitInside, callee, param = DeclName(param))));
            }
            let r = match (waits, at, c.mark) {
                (true, Waiting::Initializer, _) => rule!(InitializerWaits, callee),
                (false, _, Mark::Fork) => rule!(ForkNoWait, callee),
                // `fork` starts no call through a value (ForkValue).
                (true, Waiting::Body, Mark::None) if c.through.is_some() => {
                    rule!(AwaitMissingValue, callee)
                }
                (true, Waiting::Body, Mark::None) => match c.part.as_ref().map(|p| p.walk) {
                    Some(Kind::Release) => rule!(ReleaseWaits, callee),
                    Some(Kind::Copy) => rule!(CopyWaits, callee),
                    None => rule!(AwaitMissing, callee),
                },
                // The part that waits is refused, and no mark on the copy helps it.
                (false, _, Mark::AwaitBound) => return None,
                (false, _, Mark::Await) if copies_a_wait(c.line) => return None,
                (false, _, Mark::Await) if by_value => return None,
                (false, _, Mark::Await) => rule!(AwaitNoWait, callee),
                (true, Waiting::Body, Mark::Await | Mark::AwaitBound | Mark::Fork)
                | (false, _, Mark::None) => return None,
            };
            Some((c.line, r))
        })
    }

    /// Each global a call of frame `i` lends as `modify` to a callee that may
    /// use it by its name, with the line of the call. The callee writes the
    /// global where it lies, so a borrow of the name would dangle. The kernel
    /// refuses the callee that stores into it (`StateRead`).
    pub fn lend_rules(&self, i: usize) -> impl Iterator<Item = (usize, Rule)> + '_ {
        (self.frames[i].calls.iter().zip(&self.resolved[i])).flat_map(move |(c, k)| {
            (c.lends.iter()).filter_map(move |g| {
                let user = self.user(*k, g)?;
                let rule = rule!(
                    StateLent,
                    state = DeclName(g),
                    callee = DeclName(&c.callee),
                    user
                );
                Some((c.line, rule))
            })
        })
    }

    /// Each call of frame `i` whose callee copies a function that captures a value no copy
    /// may be made of, with its line.
    pub fn kept_rules(&self, i: usize) -> impl Iterator<Item = (usize, Rule)> + '_ {
        let f = self.frames[i];
        f.lent.iter().filter_map(move |l| {
            let call = &f.calls[l.call];
            let k = self.resolved[i][l.call];
            keeps(&self.kept, &self.callees[k], l.function).then(|| {
                let callee = DeclName(&call.callee);
                (call.line, rule!(CopyLent, callee, owned = &l.ty))
            })
        })
    }

    /// The nearest frame a call to the callee `k` runs that uses the global `g`
    /// itself. `None` where no frame does, or where the call may store into `g`.
    fn user(&self, k: usize, g: &str) -> Option<Hole> {
        let bodies = |k: usize| match &self.callees[k] {
            Callee::Bodies(idx) | Callee::Dispatched(idx) => &idx[..],
            _ => &[],
        };
        let mut met: Vec<usize> = bodies(k).to_vec();
        let solved = || met.iter().map(|j| &self.solved[*j]);
        if solved().any(|f| f.1.contains(g)) || !solved().any(|f| f.3.contains(g)) {
            return None;
        }
        let mut at = 0;
        while let Some(&j) = met.get(at) {
            let f = self.frames[j];
            if f.state.iter().any(|(n, _)| **n == *g) {
                return Some(match lambda_line(&f.name) {
                    Some(l) => Hole::Text(format!("the lambda of line {l}")),
                    None => Hole::Parts(named(&f.name).into()),
                });
            }
            let opens: &[usize] =
                match f.calls.iter().zip(&self.resolved[j]).any(
                    |(_, k)| matches!(&self.callees[*k], Callee::Atom(a) if a.has(Effect::Extern)),
                ) {
                    true => self.doors,
                    false => &[],
                };
            let next = (self.resolved[j].iter().flat_map(|k| bodies(*k)).copied())
                .chain(f.lambdas.iter().map(|d| j + d))
                .chain(opens.iter().copied());
            for n in next {
                if !met.contains(&n) {
                    met.push(n);
                }
            }
            at += 1;
        }
        met.first()
            .map(|j| Hole::Parts(named(&self.frames[*j].name).into()))
    }

    /// The effects a call to the callee `k` has.
    fn effects_of(&self, k: usize) -> Effects {
        match &self.callees[k] {
            Callee::Atom(a) => *a,
            Callee::Bodies(idx) | Callee::Dispatched(idx) => {
                (idx.iter()).fold(Effects::PURE, |s, j| s.join(self.effects[*j]))
            }
            Callee::Pure | Callee::Empty | Callee::Unknown => Effects::PURE,
        }
    }

    /// Each function frame `i` gives a parameter that does more than the parameter's
    /// `effects` clause allows, with the line of the call.
    pub fn bound_rules<'s>(
        &'s self,
        i: usize,
        src: &'s Sources<'s>,
    ) -> impl Iterator<Item = (usize, Rule)> + 's {
        (self.frames[i].bounds.iter().zip(&self.bounds[i])).filter_map(move |(b, given)| {
            let has = match given {
                Ok(k) => self.effects_of(*k),
                Err(most) => *most,
            };
            let over = has.minus(b.most);
            (!over.is_pure()).then(|| {
                let why = self.whys(over, i, src, |e| {
                    let own = |k| self.own_bodies(k, e, src);
                    given.iter().flat_map(|k| own(*k)).collect()
                });
                let (most, over) = (b.most.quoted(), over.quoted());
                let callee = DeclName(&b.callee);
                let rule = match vyrn_frontend::ast::claimed(&self.frames[i].name) {
                    Some(f) => rule!(ClaimEffects, name = DeclName(f), callee, most, over, why),
                    None => rule!(EffectsBeyond, callee, param = b.param, most, over, why),
                };
                (b.line, rule)
            })
        })
    }

    /// Each loop whose turns may run at once and each region with an `else` of frame `i` that
    /// does more than it may ([`Rows::most`]), with its line.
    pub fn row_rules<'s>(
        &'s self,
        i: usize,
        src: &'s Sources<'s>,
    ) -> impl Iterator<Item = (usize, Rule)> + 's {
        let state = Effects::PURE.with(Effect::ModuleState);
        self.frames[i].bounded.iter().filter_map(move |l| {
            let most = l.rows.most();
            let ks = || l.calls.iter().map(|c| self.resolved[i][*c]);
            // An `else` finds the module state as it was unless something stored into it.
            let reads = |k: &usize| l.rows == Rows::Else && !self.stores[*k];
            let own = l.own.join(module_state(&l.state, self.constants));
            let has = ks().fold(own, |s, k| {
                let own = self.effects_of(k);
                s.join(if reads(&k) { own.minus(state) } else { own })
            });
            let over = has.minus(most);
            (!over.is_pure()).then(|| {
                let why = self.whys(over, i, src, |e| {
                    ks().flat_map(|k| self.own_bodies(k, e, src)).collect()
                });
                let (most, over) = (most.quoted(), over.quoted());
                let rule = match l.rows {
                    Rows::Turn | Rows::Lane => rule!(LaneEffects, most, over, why),
                    Rows::Else => rule!(ElseEffects, over, why),
                };
                (l.line, rule)
            })
        })
    }

    /// The refusal of frame `i`, the body of `name` that no kernel runs, if it does what only a
    /// kernel may, with the line where it does.
    pub fn outside_rule(&self, i: usize, name: &str, src: &Sources) -> Option<(usize, Rule)> {
        if !self.effects[i].has(Effect::Lane) {
            return None;
        }
        let f = self.frames[i];
        let built = || {
            let mut all = f.lambdas.iter().map(|d| i + d);
            let l = all.find(|l| {
                let name = &self.frames[*l].name;
                self.effects[*l].has(Effect::Lane) && !gives(f, name)
            })?;
            Some((lambda_line(&self.frames[l].name)?, true))
        };
        let called = (f.calls.iter().zip(&self.resolved[i]).enumerate())
            .find(|(at, (_, k))| self.effects_of(**k).has(Effect::Lane) && !in_lane(f, *at))
            .map(|(_, (c, k))| (c.line, !self.own_bodies(*k, Effect::Lane, src).is_empty()));
        let (line, far) = called.or_else(built)?;
        let name = match name.split_once('@') {
            Some((kind, _)) => Hole::Text(format!("this {kind}")),
            None => Hole::Parts(named(name).into()),
        };
        let why = match far {
            true => self.whys(Effects::of(Effect::Lane), i, src, |_| vec![i]),
            false => Hole::Text(String::new()),
        };
        Some((line, rule!(LaneOutside, name, why)))
    }

    /// What frame `i`, the body of `name`, does beyond `most`, the bound of the
    /// function's own `effects` clause, or of the one of `member`, a protocol and its member.
    pub fn clause_rule(
        &self,
        i: usize,
        name: &str,
        most: Effects,
        member: Option<(&str, &str)>,
        src: &Sources,
    ) -> Option<Rule> {
        let over = self.effects[i].minus(most);
        (!over.is_pure()).then(|| {
            if let Some((protocol, member)) = member {
                return rule!(
                    EffectsOverMember,
                    name = DeclName(name),
                    protocol = DeclName(protocol),
                    member,
                    most = most.quoted(),
                    over = over.quoted(),
                    why = self.whys(over, i, src, |_| vec![i]),
                );
            }
            rule!(
                EffectsOverClause,
                name = DeclName(name),
                most = most.quoted(),
                over = over.quoted(),
                why = self.whys(over, i, src, |_| vec![i]),
            )
        })
    }

    /// The bodies of the program's own that a call to the callee `k` may run and
    /// that have the effect `e`.
    fn own_bodies(&self, k: usize, e: Effect, src: &Sources) -> Vec<usize> {
        let (Callee::Bodies(idx) | Callee::Dispatched(idx)) = &self.callees[k] else {
            return Vec::new();
        };
        let of = |j: &&usize| !src.foreign[**j] && self.effects[**j].has(e);
        idx.iter().filter(of).copied().collect()
    }

    /// [`Judged::why`] of each effect of `over`, from the frames `start` gives for
    /// it, each after a `; `.
    fn whys(
        &self,
        over: Effects,
        from: usize,
        src: &Sources,
        start: impl Fn(Effect) -> Vec<usize>,
    ) -> Hole {
        let each = over.iter().filter_map(|e| self.why(start(e), e, from, src));
        Hole::Parts(each.flat_map(|h| [Hole::Text("; ".into()), h]).collect())
    }

    /// Why the frames `start` have the effect `e`: the shortest chain of calls to
    /// a frame of the program's own that has it, each with its line, as a reader
    /// of frame `from` finds it. `None` where no such frame does.
    fn why(&self, start: Vec<usize>, e: Effect, from: usize, src: &Sources) -> Option<Hole> {
        let own = |k: usize| self.own_bodies(k, e, src);
        // Each frame reached, with the step that reached it: the place in `met` it
        // came from, the line there, and the call there or `None` for a lambda built.
        type Step<'c> = (usize, usize, Option<&'c Call>);
        let mut met: Vec<(usize, Option<Step>)> = start.into_iter().map(|j| (j, None)).collect();
        let mut at = 0;
        let (does, line, via) = loop {
            let &(j, _) = met.get(at)?;
            let f = self.frames[j];
            if own_of(f, self.constants).has(e) {
                break (e.does(), src.own_line(j, e, self.constants), None);
            }
            if e == Effect::Unbounded && self.cyclic[j] {
                break ("is recursive", None, None);
            }
            let calls = || {
                let all = f.calls.iter().zip(&self.resolved[j]).enumerate();
                all.filter(|(at, _)| e != Effect::Lane || !in_lane(f, *at))
                    .map(|(_, c)| c)
            };
            let ends = calls().find(|(c, k)| {
                let bodies = matches!(self.callees[**k], Callee::Bodies(_) | Callee::Dispatched(_));
                let here = self.effects_of(**k).has(e) || (e == Effect::Alloc && c.born && !bodies);
                here && own(**k).is_empty()
            });
            if let Some((c, _)) = ends {
                break (e.does(), Some(c.line), Some(&c.callee));
            }
            let called =
                calls().flat_map(|(c, k)| own(*k).into_iter().map(move |j| (j, c.line, Some(c))));
            let built = (f.lambdas.iter().map(|d| j + d))
                .filter(|l| self.effects[*l].has(e))
                .filter(|l| e != Effect::Lane || !gives(f, &self.frames[*l].name))
                .map(|l| (l, lambda_line(&self.frames[l].name).unwrap_or(0), None));
            for (to, line, call) in called.chain(built) {
                if met.iter().all(|m| m.0 != to) {
                    met.push((to, Some((at, line, call))));
                }
            }
            at += 1;
        };
        let mut steps = Vec::new();
        let mut first = at;
        while let Some((prev, line, call)) = met[first].1 {
            steps.push((prev, line, call, met[first].0));
            first = prev;
        }
        let text = |s: &str| Hole::Text(s.to_string());
        let place = |frame: usize, line: usize| {
            let file = |j: usize| src.files[j].as_deref();
            match file(frame) {
                Some(f) if file(from) != Some(f) => {
                    let shown = vyrn_frontend::loader::shown_key(f, None);
                    text(&format!(" at line {line} of `{shown}`"))
                }
                _ => text(&format!(" at line {line}")),
            }
        };
        let start = &self.frames[met[first].0].name;
        let mut out: Vec<Hole> = match lambda_line(start) {
            Some(_) => vec![text("the lambda")],
            None => named(start).into(),
        };
        for (prev, line, call, to) in steps.into_iter().rev() {
            let callee = &self.frames[to].name;
            match (call, lambda_line(callee)) {
                (None, _) => out.push(text(" builds a lambda")),
                (Some(_), Some(l)) => out.push(text(&format!(" calls the lambda of line {l}"))),
                (Some(_), None) => {
                    out.push(text(" calls "));
                    out.extend(named(callee));
                }
            }
            if let Some(c) = call.filter(|c| c.through.is_some()) {
                out.push(text(" through "));
                out.extend(named(&c.callee));
            }
            out.extend([place(met[prev].0, line), text(", which")]);
        }
        out.push(text(&format!(" {does}")));
        out.extend(line.map(|l| place(met[at].0, l)));
        // A library reads what a device holds by an intrinsic of its own, which says nothing here.
        if let Some(callee) = via.filter(|_| !e.given()) {
            out.push(text(" via "));
            out.extend(named(callee));
        }
        Some(Hole::Parts(out))
    }

    /// [`Judged::state_callees`] of every frame of `refs`, by frame id. A
    /// frame whose callees store into nothing is left out, and so is a frame
    /// without a row, which no reader can ask for.
    pub(crate) fn state_table(&self, refs: &[&Body]) -> StateCallees {
        (refs.iter().enumerate())
            .filter_map(|(i, b)| Some((b.id?, self.state_callees(i))))
            .filter(|(_, cs)| !cs.is_empty())
            .collect()
    }

    /// [`StateUse`] of every frame of `refs` with a row, by frame id. It takes the
    /// judgment so the write sets move rather than copy.
    fn into_state_uses(
        self,
        refs: &[&Body],
        kept: &[vyrn_frontend::ast::Name],
    ) -> HashMap<FnId, StateUse> {
        let steps = self.state_steps(refs, kept);
        let mut out: HashMap<FnId, StateUse> = HashMap::with_capacity(refs.len());
        for ((((b, e), Fact(_, mut writes, opens, _)), step), f) in (refs.iter().zip(&self.effects))
            .zip(self.solved)
            .zip(steps)
            .zip(self.frames)
        {
            let Some(id) = b.id else { continue };
            let u = out.entry(id).or_default();
            u.effects = u.effects.join(*e);
            u.opens |= opens;
            u.writes.append(&mut writes);
            let used = f.state.iter().map(|(g, _)| g);
            (u.names).extend(used.filter(|g| self.globals.contains(&g.as_str())).cloned());
            u.via = u.via.or(step.and_then(|j| refs.get(j)?.id));
            u.awaits_at = u.awaits_at.or(f
                .calls
                .iter()
                .find(|c| !matches!(c.mark, Mark::None | Mark::Fork))
                .map(|c| c.line));
        }
        out
    }

    /// Per body, the body it reaches a store into module state through on a
    /// shortest call path to a body whose own statements store. `None` for such
    /// a body and for one that reaches no store: state nothing stores into is the
    /// same in every instance. The path passes no frame of
    /// a module of `kept` ([`vyrn_frontend::ast::Program::instance_state`]), so a
    /// handler that joins a task or fetches still runs under `--workers`.
    fn state_steps(&self, refs: &[&Body], kept: &[vyrn_frontend::ast::Name]) -> Vec<Option<usize>> {
        // A served frame past `refs` has no body to name its module, so it is none of them.
        let kept = |i: usize| {
            let file = refs.get(i).and_then(|b| b.file.as_deref());
            file.is_some_and(|f| kept.iter().any(|k| *k == f))
        };
        let touches = |i: usize| self.effects[i].has(Effect::ModuleState) && !kept(i);
        let mut depth: Vec<Option<usize>> = (0..self.frames.len())
            .map(|i| {
                (self.frames[i].state.iter().any(|(_, stored)| *stored) && !kept(i)).then_some(0)
            })
            .collect();
        let mut steps = vec![None; self.frames.len()];
        // Round `r` gives depth `r` to each touching body with an edge to depth
        // `r - 1`. A round that gives none ends the walk, and every touching body
        // has a finite depth, so it ends after at most one round per body.
        for r in 1.. {
            let mut gave = false;
            for i in 0..depth.len() {
                if depth[i].is_some() || !touches(i) {
                    continue;
                }
                if let Some(&j) = self.edges[i].iter().find(|j| depth[**j] == Some(r - 1)) {
                    (depth[i], steps[i], gave) = (Some(r), Some(j), true);
                }
            }
            if !gave {
                break;
            }
        }
        steps
    }
}

/// What a call into one frame may do, by the effect judgment. An `extern`
/// effect is a host import, which may call an export back.
#[derive(Debug, Clone, Default)]
pub struct StateUse {
    /// Its effect set.
    pub effects: Effects,
    /// The globals it may store into.
    pub writes: BTreeSet<vyrn_frontend::ast::Name>,
    /// The `mut` globals its own statements name.
    pub names: BTreeSet<vyrn_frontend::ast::Name>,
    /// The frame a call into it reaches module state through, one step on a
    /// shortest call path ([`crate::World::state_path`]). `None` where its own
    /// statements touch module state, and where it touches none.
    pub via: Option<FnId>,
    /// The line of its first call marked `await`, if it marks one.
    pub awaits_at: Option<usize>,
    /// Whether a call into it may run a body another program supplies: it or
    /// a callee calls through a function value, by a protocol method or
    /// projection name, or a name nobody attributes. Then the program decides
    /// what the call stores, and so which borrows a call ends.
    pub opens: bool,
}

/// What a call to `callee` in the frame `frame` may store into module state, by
/// `state`, the effect judgment of the program being placed. A frame without
/// a row stores into none.
pub fn state_call<'s>(
    state: &'s StateCallees,
    frame: Option<FnId>,
    callee: &str,
) -> Option<&'s StateCall> {
    (frame.and_then(|f| state.get(&f)))?
        .iter()
        .find(|c| c.callee == callee)
}

/// The globals a call to `callee` in the frame `frame` may store into
/// ([`state_call`]). The kernel ends every borrow of one of them at the call.
pub fn writes_state(
    state: &StateCallees,
    frame: Option<FnId>,
    callee: &str,
) -> Vec<vyrn_frontend::ast::Name> {
    (state_call(state, frame, callee)).map_or_else(Vec::new, |c| c.stores.clone())
}

/// What two bodies a call may run still read of the parameters once they waited.
/// `None` where they take different ones.
fn both_held(
    a: Option<Vec<(bool, bool)>>,
    b: Option<Vec<(bool, bool)>>,
) -> Option<Vec<(bool, bool)>> {
    let (mut a, b) = (a?, b?);
    let same = a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| a.0 == b.0);
    (a.iter_mut().zip(&b)).for_each(|(a, b)| a.1 |= b.1);
    same.then_some(a)
}

/// Per frame, whether it may still read each parameter once it waited: its own rows do,
/// or a call it hands the parameter to.
fn late(frames: &[&Walked], resolved: &[Vec<usize>], callees: &[Callee]) -> Vec<Vec<bool>> {
    let mut late: Vec<Vec<bool>> = (frames.iter())
        .map(|f| f.held.iter().map(|h| h.late).collect())
        .collect();
    let reads = |late: &[Vec<bool>], k: usize, slot| match &callees[k] {
        Callee::Bodies(idx) | Callee::Dispatched(idx) => idx.iter().any(|j| {
            let fns = frames[*j].held.iter().map(|h| h.function);
            // A frame that marks no `await` ends before another task runs.
            !late[*j].is_empty() && crate::held::taken(fns, slot).is_none_or(|p| late[*j][p])
        }),
        Callee::Pure | Callee::Empty => false,
        Callee::Atom(_) | Callee::Unknown => true,
    };
    // Each round but the last sets a flag, and no round clears one.
    let mut grew = true;
    while std::mem::take(&mut grew) {
        for (i, f) in frames.iter().enumerate() {
            for (p, h) in f.held.iter().enumerate() {
                if !late[i][p]
                    && (h.into.iter()).any(|(c, slot)| reads(&late, resolved[i][*c], *slot))
                {
                    (late[i][p], grew) = (true, true);
                }
            }
        }
    }
    late
}

/// Per frame, the parameters whose function it copies into a value of its own: its own rows
/// do, or a call it hands the function to. A function that gives itself a lambda over its
/// parameter makes a value of the parameter after the first turn
/// ([`crate::core::bind_targets`]), which is a copy too.
fn kept(frames: &[&Walked], resolved: &[Vec<usize>], callees: &[Callee]) -> Vec<Vec<usize>> {
    let handed = |i: usize, k: &Kept| -> Vec<(usize, Handed)> {
        let bodies = |h: &Handed| match &callees[resolved[i][h.call]] {
            Callee::Bodies(idx) | Callee::Dispatched(idx) => idx.to_vec(),
            Callee::Pure | Callee::Empty | Callee::Atom(_) | Callee::Unknown => Vec::new(),
        };
        let each = |h: &Handed| bodies(h).into_iter().map(|j| (j, *h)).collect::<Vec<_>>();
        k.into.iter().flat_map(each).collect()
    };
    let turns = |i: usize, k: &Kept| {
        let wrapped = handed(i, k).into_iter().filter(|(_, h)| h.wrapped);
        let mut met: Vec<(usize, usize)> = wrapped.map(|(j, h)| (j, h.function)).collect();
        let mut at = 0;
        while let Some(&(j, function)) = met.get(at) {
            at += 1;
            for k in frames[j].kept.iter().filter(|k| k.function == function) {
                for (j, h) in handed(j, k) {
                    if !met.contains(&(j, h.function)) {
                        met.push((j, h.function));
                    }
                }
            }
        }
        met.contains(&(i, k.function))
    };
    let mut kept: Vec<Vec<usize>> = (frames.iter().enumerate())
        .map(|(i, f)| {
            let own = f.kept.iter().filter(|k| k.own || turns(i, k));
            own.map(|k| k.function).collect()
        })
        .collect();
    // Each round but the last adds a parameter, and no round removes one.
    let mut grew = true;
    while std::mem::take(&mut grew) {
        for (i, f) in frames.iter().enumerate() {
            for k in &f.kept {
                let keeps = |h: &Handed| keeps(&kept, &callees[resolved[i][h.call]], h.function);
                if !kept[i].contains(&k.function) && k.into.iter().any(keeps) {
                    kept[i].push(k.function);
                    grew = true;
                }
            }
        }
    }
    kept
}

/// Whether `callee` copies the function its parameter `at` takes, counted among those that
/// take one. An intrinsic takes what it keeps as `consume`, which is a move.
fn keeps(kept: &[Vec<usize>], callee: &Callee, at: usize) -> bool {
    match callee {
        Callee::Bodies(idx) | Callee::Dispatched(idx) => idx.iter().any(|j| kept[*j].contains(&at)),
        Callee::Pure | Callee::Empty | Callee::Atom(_) | Callee::Unknown => false,
    }
}

/// The module state among the globals `used`, as an effect.
fn module_state<'g>(
    used: impl IntoIterator<Item = &'g vyrn_frontend::ast::Name>,
    constants: &HashSet<&str>,
) -> Effects {
    match used.into_iter().any(|g| !constants.contains(g.as_str())) {
        true => Effects::of(Effect::ModuleState),
        false => Effects::PURE,
    }
}

/// The atoms of `f`'s own statements, its use of module state included.
fn own_of(f: &Walked, constants: &HashSet<&str>) -> Effects {
    (f.own).join(module_state(f.state.iter().map(|(g, _)| g), constants))
}

/// Walks every frame of `bodies`, on every thread. A body's lambdas are
/// joined only when their frames are in `bodies`, and each comes after the
/// frame that builds it, as [`Body::frames`] lists them. A call of a function in
/// `differs` names its instance ([`Call::instance`]).
fn walk_frames(bodies: &[&Body], own: &Owned, differs: &HashSet<&str>) -> Vec<Walked> {
    let mut out = vyrn_frontend::par::in_parallel(
        bodies,
        // A frame's walk takes about 3 us on `site/export.vyrn`; each weighs one.
        |_| 1,
        || (),
        |_, b| walk(b, own, Some(differs)).out,
    );
    let index: HashMap<*const Body, usize> = bodies
        .iter()
        .enumerate()
        .map(|(i, b)| (*b as *const Body, i))
        .collect();
    for (i, (b, walked)) in bodies.iter().zip(&mut out).enumerate() {
        walked.lambdas = (b.lambdas.iter())
            .filter_map(|l| index.get(&(l as *const Body)))
            .map(|j| {
                j.checked_sub(i)
                    .expect("a lambda frame comes after the frame that builds it")
            })
            .collect();
    }
    out
}

/// A frame's effect set, the globals it may store to, whether it opens
/// ([`StateUse::opens`]), and which of the globals some call lends it may use.
#[derive(Debug, Clone)]
struct Fact(
    Effects,
    BTreeSet<vyrn_frontend::ast::Name>,
    bool,
    BTreeSet<vyrn_frontend::ast::Name>,
);

impl crate::fixpoint::Lattice for Fact {
    fn join(&mut self, o: &Fact) -> bool {
        let before = (self.0, self.1.len(), self.2, self.3.len());
        self.0 = self.0.join(o.0);
        self.1.extend(o.1.iter().cloned());
        self.2 |= o.2;
        self.3.extend(o.3.iter().cloned());
        (self.0, self.1.len(), self.2, self.3.len()) != before
    }
}

/// Returns the effect set of every frame in `frames`, to a fixpoint.
/// `resolve` says what a callee name is; `through` says what a function type
/// may hold, for a call through a local. A wait may store into every one of
/// `globals`, because the host runs other tasks before it ends. `doors` are the
/// frames a host import may call back. A use of one of `constants` is no effect.
pub fn judge<'a>(
    frames: &'a [&'a Walked],
    (globals, constants): (&'a [&'a str], &'a HashSet<&'a str>),
    doors: &'a [usize],
    resolve: &mut dyn FnMut(&str) -> Callee<'a>,
    through: &mut dyn FnMut(&Type) -> Callee<'a>,
) -> Judged<'a> {
    let mut own: Vec<Fact> = Vec::with_capacity(frames.len());
    let mut edges: Vec<Vec<usize>> = Vec::with_capacity(frames.len());
    let mut unknown = Vec::new();
    let mut empty = Vec::new();
    let mut via = Vec::new();
    let mut resolved = Vec::with_capacity(frames.len());
    let mut callees: Vec<Callee<'a>> = Vec::new();
    let mut named: HashMap<&str, usize> = HashMap::new();
    let mut typed: HashMap<&Type, usize> = HashMap::new();
    let mut holds: HashMap<(Kind, &Type), Option<Held<'a>>> = HashMap::new();
    // The frame (plus one) whose edges last took a callee's bodies: many calls
    // to one callee add them once.
    let mut taken: Vec<usize> = Vec::new();
    // Each fork's frame and callee: the forker takes the task's effects but `waits`,
    // since the task runs to its first wait there and no other task does.
    let mut forks: Vec<(usize, usize)> = Vec::new();
    let waits = Effects::of(Effect::Waits);
    let lane = Effects::of(Effect::Lane);
    let mut bounds = Vec::with_capacity(frames.len());
    for (i, f) in frames.iter().enumerate() {
        let given = (f.bounds.iter()).map(|b| {
            callees.push(match &b.given {
                Given::Within(most) => return Err(*most),
                Given::Fn(name) => resolve(name),
                Given::Value(ty) => through(ty),
                Given::Lambda(name) => {
                    let at = (f.lambdas.iter().map(|d| i + d)).filter(|j| frames[*j].name == *name);
                    Callee::Bodies(at.collect())
                }
            });
            Ok(callees.len() - 1)
        });
        bounds.push(given.collect());
        let mut e = own_of(f, constants);
        let mut to: Vec<usize> = Vec::new();
        let mut ids = Vec::with_capacity(f.calls.len());
        let (mut opens, mut anywhere) = (false, false);
        for c in &f.calls {
            // A call through a value reaches what the value's type may hold;
            // any other callee is resolved by name.
            let part = c.part.as_ref();
            let most = c.most.or_else(|| {
                let p = part?;
                let held = holds
                    .entry((p.walk, p.value.as_ref()?))
                    .or_insert_with_key(|(k, ty)| held(*k, ty, frames, through));
                let (rows, most) = held.as_ref()?;
                (!rows.contains(c.callee.as_str())).then_some(*most)
            });
            // A lambda's frame copies no capture: the copy of its value does.
            if part.is_some_and(|p| p.captured && p.walk == Kind::Copy) {
                callees.push(Callee::Pure);
                ids.push(callees.len() - 1);
                continue;
            }
            anywhere |= stores_any(most);
            let k = match (&c.through, most) {
                // The clause on the value's parameter answers for it.
                (_, Some(most)) => {
                    callees.push(Callee::Atom(most.minus(lane)));
                    callees.len() - 1
                }
                (None, None) => {
                    let mut at = |name| {
                        *named.entry(name).or_insert_with(|| {
                            callees.push(resolve(name));
                            callees.len() - 1
                        })
                    };
                    // An instance with no body here answers as its function does.
                    let one = c.instance.as_deref().map(&mut at);
                    let all = at(&c.callee);
                    one.filter(|k| matches!(callees[*k], Callee::Bodies(_)))
                        .unwrap_or(all)
                }
                (Some(ty), None) => {
                    let k = *typed.entry(ty).or_insert_with(|| {
                        callees.push(through(ty));
                        callees.len() - 1
                    });
                    if matches!(callees[k], Callee::Bodies(_)) {
                        via.push((i, c.callee.clone()));
                    }
                    k
                }
            };
            let callee = &callees[k];
            opens |=
                c.through.is_some() || matches!(callee, Callee::Dispatched(_) | Callee::Unknown);
            anywhere |= matches!(callee, Callee::Atom(a) if stores_any(Some(*a)));
            match callee {
                Callee::Atom(a) if c.mark == Mark::Fork => e = e.join(a.minus(waits.join(lane))),
                Callee::Atom(a) => e = e.join(a.minus(lane)),
                Callee::Bodies(_) | Callee::Dispatched(_) if c.mark == Mark::Fork => {
                    forks.push((i, k))
                }
                Callee::Bodies(idx) | Callee::Dispatched(idx) => {
                    taken.resize(taken.len().max(k + 1), 0);
                    if std::mem::replace(&mut taken[k], i + 1) != i + 1 {
                        to.extend(idx.iter().copied());
                    }
                }
                Callee::Pure => {}
                Callee::Empty => empty.push((i, c.callee.clone(), c.line)),
                Callee::Unknown => unknown.push((i, c.callee.clone(), c.line)),
            }
            // An owned result of a call that is no user body is an
            // allocation; a user callee's own set answers for it.
            if c.born && !matches!(callee, Callee::Bodies(_) | Callee::Dispatched(_)) {
                e = e.with(Effect::Alloc);
            }
            ids.push(k);
        }
        // The body that builds a lambda value can run its frame.
        to.extend(f.lambdas.iter().map(|d| i + d));
        to.sort_unstable();
        to.dedup();
        let mut writes: BTreeSet<_> = (f.state.iter())
            .filter(|(_, stored)| *stored)
            .map(|(g, _)| g.clone())
            .collect();
        if anywhere {
            writes.extend(globals.iter().map(|g| vyrn_frontend::ast::Name::from(*g)));
        }
        own.push(Fact(e, writes, opens, BTreeSet::new()));
        edges.push(to);
        resolved.push(ids);
    }
    // Only a lent global's uses are asked for, so a program that lends none joins none.
    let lent: BTreeSet<&str> = (frames.iter().zip(&resolved))
        .flat_map(|(f, ks): (_, &Vec<usize>)| f.calls.iter().zip(ks))
        .filter(|(_, k)| matches!(callees[**k], Callee::Bodies(_) | Callee::Dispatched(_)))
        .flat_map(|(c, _)| c.lends.iter().map(|g| g.as_str()))
        .collect();
    if !lent.is_empty() {
        for (fact, f) in own.iter_mut().zip(frames) {
            let used = f.state.iter().map(|(g, _)| g);
            fact.3 = used
                .filter(|g| lent.contains(g.as_str()))
                .cloned()
                .collect();
        }
    }
    let mut cyclic = vec![false; frames.len()];
    let components = crate::fixpoint::components(&edges);
    for comp in components.iter() {
        if crate::fixpoint::Components::cyclic(comp, &edges) {
            for &i in comp {
                cyclic[i] = true;
                own[i].0 = own[i].0.with(Effect::Unbounded);
            }
        }
    }
    // Effect sets and the program's globals are finite, so the joins end. A task can
    // reach its forker, so the solve repeats until no forker grows.
    let solved = match forks.is_empty() {
        true => crate::fixpoint::solve_over(&components, own, &edges),
        false => loop {
            let solved = crate::fixpoint::solve_over(&components, own.clone(), &edges);
            let mut grew = false;
            for &(i, k) in &forks {
                let (Callee::Bodies(idx) | Callee::Dispatched(idx)) = &callees[k] else {
                    continue;
                };
                for &j in idx.iter() {
                    let mut task = solved[j].clone();
                    task.0 = task.0.minus(waits);
                    grew |= crate::fixpoint::Lattice::join(&mut own[i], &task);
                }
            }
            if !grew {
                break solved;
            }
        },
    };
    let mut solved = solved;
    for i in lanes(frames, &resolved, &callees) {
        solved[i].0 = solved[i].0.join(lane);
    }
    let mut own_stores: Vec<BTreeSet<_>> = solved.iter().map(|f| f.1.clone()).collect();
    let late = late(frames, &resolved, &callees);
    let kept = kept(frames, &resolved, &callees);
    let reentered: BTreeSet<_> = (doors.iter())
        .flat_map(|d| solved[*d].3.iter().cloned())
        .collect();
    // A host's function may call an export, which runs to its end or its first wait.
    let restored: BTreeSet<_> = (doors.iter())
        .flat_map(|d| own_stores[*d].iter().cloned())
        .collect();
    for (Fact(e, writes, _, uses), own) in solved.iter_mut().zip(&mut own_stores) {
        if e.has(Effect::Waits) {
            writes.extend(globals.iter().map(|g| vyrn_frontend::ast::Name::from(*g)));
        }
        if e.has(Effect::Extern) {
            writes.extend(restored.iter().cloned());
            own.extend(restored.iter().cloned());
            uses.extend(reentered.iter().cloned());
        }
    }
    let effects = solved.iter().map(|f| f.0).collect();
    let stores = (callees.iter())
        .map(|c| match c {
            Callee::Bodies(idx) | Callee::Dispatched(idx) => {
                idx.iter().any(|j| !solved[*j].1.is_empty())
            }
            Callee::Atom(a) => {
                (stores_any(Some(*a)) || a.has(Effect::Waits)) && !globals.is_empty()
                    || a.has(Effect::Extern) && !restored.is_empty()
            }
            Callee::Pure | Callee::Empty | Callee::Unknown => false,
        })
        .collect();
    Judged {
        effects,
        unknown,
        empty,
        through: via,
        frames,
        resolved,
        bounds,
        edges,
        cyclic,
        callees,
        stores,
        solved,
        own_stores,
        late,
        kept,
        globals,
        constants,
        doors,
        restored,
    }
}

/// Whether frame `f` gives the lambda `name` to a parameter that answers for what only a lane
/// may do ([`Effect::given`]).
fn gives(f: &Walked, name: &str) -> bool {
    (f.bounds.iter())
        .any(|b| b.most.has(Effect::Lane) && matches!(&b.given, Given::Lambda(n) if **n == *name))
}

/// Whether the call at `at` of frame `f` is one of a loop a device may run.
fn in_lane(f: &Walked, at: usize) -> bool {
    (f.bounded.iter()).any(|l| l.rows == Rows::Lane && l.calls.contains(&at))
}

/// The frames that do what only a lane of a device may, outside what they give a device.
fn lanes(frames: &[&Walked], resolved: &[Vec<usize>], callees: &[Callee]) -> Vec<usize> {
    let atom = |k: usize| matches!(&callees[k], Callee::Atom(a) if a.has(Effect::Lane));
    if !(0..callees.len()).any(atom) {
        return Vec::new();
    }
    let calls = |i: usize| {
        let ks = resolved[i].iter().copied().enumerate();
        ks.filter(move |(at, _)| !in_lane(frames[i], *at))
            .map(|(_, k)| k)
    };
    let mut callers: Vec<Vec<usize>> = vec![Vec::new(); frames.len()];
    for (i, f) in frames.iter().enumerate() {
        for k in calls(i) {
            if let Callee::Bodies(idx) | Callee::Dispatched(idx) = &callees[k] {
                idx.iter().for_each(|j| callers[*j].push(i));
            }
        }
        let built = f.lambdas.iter().map(|d| i + d);
        for l in built.filter(|l| !gives(f, &frames[*l].name)) {
            callers[l].push(i);
        }
    }
    let mut met: Vec<usize> = (0..frames.len()).filter(|i| calls(*i).any(atom)).collect();
    let mut seen = vec![false; frames.len()];
    met.iter().for_each(|i| seen[*i] = true);
    let mut at = 0;
    while let Some(&i) = met.get(at) {
        for &c in &callers[i] {
            if !std::mem::replace(&mut seen[c], true) {
                met.push(c);
            }
        }
        at += 1;
    }
    met
}

/// Whether a call no body answers for, of the effects `set`, may store into any global
/// before it waits.
fn stores_any(set: Option<Effects>) -> bool {
    set.is_some_and(|s| s.has(Effect::ModuleState))
}

fn global_root(p: &Place) -> Option<&String> {
    match p {
        Place::Global(g) => Some(g),
        Place::Name(_) => None,
        Place::Field(b, _) | Place::Elem(b, _) | Place::Key(b, _) => global_root(b),
    }
}

/// Returns the first global `b`'s own statements store into, as the effect
/// judgment reads them; `None` when they store into no module state.
pub fn first_stored(b: &Body, own: &Owned) -> Option<String> {
    let state = walk(b, own, None).out.state;
    (state.into_iter().find(|(_, stored)| *stored)).map(|(g, _)| g.to_string())
}

/// Walks the frame `b`: its own statements and its names' releases.
fn walk<'a>(b: &'a Body, own: &'a Owned, differs: Option<&'a HashSet<&'a str>>) -> Walk<'a> {
    let mut w = Walk::new(b, own.types());
    w.differs = differs;
    w.out.bounds = b.bounds.clone();
    for ((line, _), at) in &b.indexed {
        w.call(
            (at, None),
            (None, None),
            *line,
            (false, false),
            Mark::None,
            Vec::new(),
        );
    }
    for (s, _) in rows(&b.stmts) {
        w.stmt(s);
        let own = w.out.own;
        if !own.has(Effect::Unbounded) && crate::verdict::open_loop(s, b).is_some() {
            w.out.own = own.with(Effect::Unbounded);
        }
    }
    // A closure owns its captures where it outlives the frame that built it, and then
    // releases them.
    let captured = |i: &NameInfo| i.borrow_kind == Some(BorrowKind::Capture);
    let owned = |i: &&NameInfo| !i.borrow || captured(i);
    // Two names of one type run the same releases, so the first says it for both.
    let mut said: Vec<&NameInfo> = Vec::new();
    for info in (b.names.iter()).filter(|i| owned(i) && !i.runs.is_empty()) {
        let same = |o: &&NameInfo| {
            (&o.ty, o.most, &o.borrow_kind) == (&info.ty, info.most, &info.borrow_kind)
        };
        if !said.iter().any(same) {
            said.push(info);
            w.runs(info, Kind::Release, captured(info), own);
        }
    }
    crate::core::each_copied(b, &mut |i| {
        w.runs(i, Kind::Copy, false, own);
    });
    for i in (b.names.iter()).filter(|i| captured(i) && !i.copies.is_empty()) {
        w.runs(i, Kind::Copy, true, own);
    }
    // Their releases and copies again, for the rows that make them.
    for (at, turn) in std::mem::take(&mut w.bounded).into_iter().enumerate() {
        let from = w.out.calls.len();
        for n in crate::lanes::bound(turn) {
            let info = &b.names[n.index()];
            if !info.borrow {
                w.runs(info, Kind::Release, false, own);
            }
        }
        for (s, _) in rows(turn) {
            crate::core::copied(s, &b.names, &mut |i| w.runs(i, Kind::Copy, false, own));
        }
        let calls = from..w.out.calls.len();
        w.out.bounded[at].calls.extend(calls);
    }
    let marked = w.out.calls.iter().enumerate();
    let marked: Vec<usize> = (marked.filter(|(_, c)| c.mark.awaits()))
        .map(|(i, _)| i)
        .collect();
    w.out.held = crate::held::held(b, &marked);
    (w.out.kept, w.out.lent) = crate::held::kept(b, &w.targets, own);
    w
}

/// One frame's walk, which resolves no callee.
struct Walk<'a> {
    body: &'a Body,
    /// The program's type declarations, which name a `fn` type an argument has.
    decls: &'a HashMap<String, TypeDecl>,
    /// The rows each of `out.bounded` is about.
    bounded: Vec<&'a [St]>,
    /// The line of the region with an `else` the row before opened.
    opened: Option<usize>,
    /// The generic functions whose instances may differ in effects: a bound calls
    /// the impl of each one's type, and `await` may wait or not.
    differs: Option<&'a HashSet<&'a str>>,
    /// Each call that gives its callee functions, as a place in `out.calls`.
    targets: Vec<(usize, &'a [Target])>,
    out: Walked,
}

impl<'a> Walk<'a> {
    fn new(body: &'a Body, decls: &'a HashMap<String, TypeDecl>) -> Walk<'a> {
        Walk {
            body,
            decls,
            bounded: Vec::new(),
            opened: None,
            differs: None,
            targets: Vec::new(),
            out: Walked {
                name: body.name.as_str().into(),
                own: Effects::PURE,
                state: Vec::new(),
                calls: Vec::new(),
                lambdas: Vec::new(),
                bounds: Vec::new(),
                bounded: Vec::new(),
                held: Vec::new(),
                kept: Vec::new(),
                lent: Vec::new(),
            },
        }
    }

    fn stmt(&mut self, s: &'a St) {
        let opened = std::mem::replace(&mut self.opened, crate::attempts::opens(s));
        match s {
            St::Let(n, rhs) => {
                let line = self.body.names[n.index()].line;
                let made = rhs.allocates(&self.body.names, Some(*n));
                self.rhs(rhs, line, made.is_some());
                if let Rhs::Read(p) | Rhs::Take(p) = rhs {
                    self.place(p);
                }
                // An owned name born of a primitive or a literal is an
                // allocation; one born of a call is judged at the call.
                if matches!(made, Some(Made::Prim(_) | Made::Make(_))) {
                    self.out.own = self.out.own.with(Effect::Alloc);
                }
            }
            St::Do { rhs, line, .. } => self.rhs(rhs, *line, false),
            // The rows of a loop come right after it ([`rows`]), and so do its calls.
            St::Loop {
                body,
                lanes: Some(l),
                ..
            } => {
                let rows = match l.awaited {
                    true => Rows::Lane,
                    false => Rows::Turn,
                };
                self.bounds(rows, self.body.names[l.turn.index()].line, body)
            }
            St::Block {
                body,
                memory: vyrn_frontend::core::Memory::Placed,
                ..
            } => {
                if let Some(line) = opened {
                    self.bounds(Rows::Else, line, body);
                }
            }
            St::Loop { .. } => {}
            St::Trap | St::Check(_) => self.out.own = self.out.own.with(Effect::Trap),
            St::Store { place, .. } => {
                if let Some(g) = global_root(place) {
                    self.uses(g, true);
                }
                self.place(place)
            }
            St::Drop(..)
            | St::Row { .. }
            | St::If { .. }
            | St::Block { .. }
            | St::Switch { .. }
            | St::Break { .. }
            | St::Continue { .. }
            | St::Return { .. } => {}
        }
    }

    /// Records that `body`, the rows right after this one, may do less than the frame.
    fn bounds(&mut self, which: Rows, line: usize, body: &'a [St]) {
        let mut own = Walk::new(self.body, self.decls);
        rows(body).for_each(|(s, _)| own.stmt(s));
        // A region with an `else` may read module state, as it may read a file.
        let mut state = own.out.state;
        if which == Rows::Else && !state.iter().any(|(_, stored)| *stored) {
            state.clear();
        }
        let from = self.out.calls.len();
        self.bounded.push(body);
        self.out.bounded.push(Bounded {
            rows: which,
            line,
            own: own.out.own,
            state: state.into_iter().map(|(g, _)| g).collect(),
            calls: (from..from + own.out.calls.len()).collect(),
        });
    }

    /// Records a use of the global `g`, a store into it where `stores`, and
    /// returns its name.
    fn uses(&mut self, g: &str, stores: bool) -> vyrn_frontend::ast::Name {
        if let Some((n, stored)) = self.out.state.iter_mut().find(|(n, _)| **n == *g) {
            *stored |= stores;
            return n.clone();
        }
        let n: vyrn_frontend::ast::Name = g.into();
        self.out.state.push((n.clone(), stores));
        n
    }

    /// A place rooted at a global is module state; one rooted at a name is the
    /// frame's own and has no effect.
    fn place(&mut self, p: &'a Place) {
        match p {
            Place::Global(g) => {
                self.uses(g, false);
            }
            Place::Name(_) => {}
            Place::Field(b, _) | Place::Elem(b, _) | Place::Key(b, _) => self.place(b),
        }
    }

    /// Records `r` when it is a call; `born` when it binds an owned result.
    fn rhs(&mut self, r: &'a Rhs, line: usize, born: bool) {
        let Rhs::Call {
            callee,
            solved,
            kind,
            args,
            awaits,
            targets,
            ..
        } = r
        else {
            return;
        };
        // A place argument is the place the call writes.
        let mut lends = Vec::new();
        for (a, _) in args {
            if let Arg::Place(p) = a {
                if let Some(g) = global_root(p) {
                    lends.push(self.uses(g, true));
                }
                self.place(p);
            }
        }
        let mark = match (awaits, kind) {
            (Some(c), _) if c.bound => Mark::AwaitBound,
            (Some(_), _) => Mark::Await,
            (None, vyrn_frontend::core::Callee::Fork(_)) => Mark::Fork,
            (None, _) => Mark::None,
        };
        // Only a mark reads whether a call passes a value (Judged::wait_rules).
        let passes = mark != Mark::None && self.passes(args, targets);
        let value = kind.value().map(|n| &self.body.names[n.index()]);
        let (through, most) = (value.map(|i| i.ty.clone()), value.and_then(|i| i.most));
        let differs = self.differs.is_some_and(|d| d.contains(callee.as_str()));
        let instance = (differs && !solved.is_empty()).then(|| {
            let given: Vec<_> = solved.iter().map(|(_, t)| t.clone()).collect();
            crate::spell(callee, &given).into()
        });
        let callee = (callee.as_str(), instance);
        if !targets.is_empty() {
            self.targets.push((self.out.calls.len(), targets));
        }
        self.call(callee, (through, most), line, (born, passes), mark, lends);
    }

    /// Whether a call with `args` and `targets` passes a function value: a
    /// target the specialization binds, or an argument of a `fn` type.
    fn passes(&self, args: &[(Arg, Capability)], targets: &[Target]) -> bool {
        !targets.is_empty()
            || args.iter().any(|(a, _)| {
                let Arg::Val(Val::Name(n)) = a else {
                    return false;
                };
                let ty = &self.body.names[n.index()].ty;
                matches!(
                    &*vyrn_frontend::types::resolved(ty, self.decls),
                    Type::Fn(..)
                )
            })
    }

    /// Records a call to `callee` and the instance it runs, with the type of the function value it runs
    /// through, the most an `effects` clause lets it do, whether it binds an owned
    /// result, whether it passes a value and the globals it lends.
    fn call(
        &mut self,
        (callee, instance): (&str, Option<vyrn_frontend::ast::Name>),
        (through, most): (Option<Type>, Option<Effects>),
        line: usize,
        (born, passes): (bool, bool),
        mark: Mark,
        lends: Vec<vyrn_frontend::ast::Name>,
    ) {
        self.out.calls.push(Call {
            callee: callee.into(),
            instance,
            through,
            most,
            line,
            born,
            passes,
            mark,
            lends,
            part: None,
        });
    }

    /// Records the declared functions the release or the copy of `info` may call.
    fn runs(&mut self, info: &NameInfo, walk: Kind, captured: bool, own: &Owned) {
        let all = match walk {
            Kind::Release => &info.runs,
            Kind::Copy => &info.copies,
        };
        let mut call = |callee: &str, value: Option<Type>| {
            self.out.calls.push(Call {
                callee: callee.into(),
                instance: None,
                through: None,
                // A clause covers what a function given for it captures.
                most: info.most,
                line: info.line,
                born: false,
                passes: false,
                mark: Mark::None,
                lends: Vec::new(),
                part: Some(Part {
                    walk,
                    captured,
                    value,
                }),
            })
        };
        if info.most.is_some() || !own.may_hold_function(&info.ty) {
            return all.iter().for_each(|r| call(r, None));
        }
        let (rows, values) = own.apart(walk, &info.ty);
        rows.iter().for_each(|r| call(r, None));
        for v in &values {
            let held = all.iter().filter(|r| !rows.contains(r));
            held.for_each(|r| call(r, Some(v.clone())));
        }
    }
}

/// What the release or the copy of a function value calls: the declared ones of
/// what the functions of its type capture, by name, and the most a clause lets
/// those of the captured parameters do.
type Held<'a> = (HashSet<&'a str>, Effects);

/// Returns what `walk` calls on a value of the function type `ty`, by the
/// captures of every function `through` says the type may hold, and of those
/// that they capture. `None` where `through` cannot say.
fn held<'a>(
    walk: Kind,
    ty: &'a Type,
    frames: &'a [&'a Walked],
    through: &mut dyn FnMut(&Type) -> Callee<'a>,
) -> Option<Held<'a>> {
    let mut out = Held::default();
    let mut types = vec![ty];
    let mut at = 0;
    // Each type of the program's captures is taken once.
    while let Some(ty) = types.get(at) {
        at += 1;
        let idx = match through(ty) {
            Callee::Bodies(idx) => idx,
            Callee::Empty => continue,
            _ => return None,
        };
        for c in idx.iter().flat_map(|i| &frames[*i].calls) {
            match &c.part {
                Some(r) if r.captured && r.walk == walk => match (c.most, &r.value) {
                    (Some(most), _) => out.1 = out.1.join(most),
                    (None, None) => {
                        out.0.insert(&c.callee);
                    }
                    (None, Some(t)) if !types.contains(&t) => types.push(t),
                    (None, Some(_)) => {}
                },
                _ => {}
            }
        }
    }
    Some(out)
}

/// Returns the floor's judged capabilities each module of a checked `program`
/// reaches; the pipeline passes it to [`vyrn_frontend::floor::decide`].
///
/// A module reaches a capability when an instance declared in it does, as
/// the placer judged it ([`crate::World::reached`]), unless the instance is a
/// library function no entry of the program reaches ([`crate::world::unreached`]):
/// the artifact holds no code of it. The same holds of a device's host
/// ([`crate::sends::hosts_alone`]) in an artifact with no foreign library. The floor keeps its own
/// carrier and line and drops the rows this does not confirm. A module-scope `let` and a `where` predicate have no instance, so
/// they are read from the AST with [`vyrn_frontend::floor::call_carrier`].
pub fn reaches(
    program: &vyrn_frontend::ast::Program,
    world: &crate::World,
) -> Vec<(String, floor::Capability)> {
    let mut out: Vec<(String, floor::Capability)> = Vec::new();
    let mut add = |module: Option<&str>, cap: floor::Capability| {
        let key = module.unwrap_or_default().to_string();
        if !out.iter().any(|(m, c)| *m == key && *c == cap) {
            out.push((key, cap));
        }
    };

    let externs = floor::declared_carriers(program);
    let spells = |e: &vyrn_frontend::ast::Expr| -> Vec<floor::Capability> {
        let mut e = e.clone();
        let mut found: Vec<floor::Capability> = Vec::new();
        vyrn_frontend::project::walk_bare(&mut e, &mut |x| {
            if let vyrn_frontend::ast::Expr::Call { name, .. } = x {
                if let Some(cap) = floor::call_carrier(name, &externs) {
                    found.push(cap);
                }
            }
        });
        found
    };
    let mut declared: Vec<(Option<vyrn_frontend::ast::Name>, floor::Capability)> = Vec::new();
    for g in &program.globals {
        declared.extend(spells(&g.init).into_iter().map(|c| (g.module.clone(), c)));
    }
    for t in &program.type_decls {
        if let Some(p) = &t.predicate {
            declared.extend(spells(p).into_iter().map(|c| (t.module.clone(), c)));
        }
    }
    for (module, cap) in declared {
        add(module.as_deref(), cap);
    }

    let rows: Vec<(Effect, floor::Capability)> = Effect::ALL
        .into_iter()
        .filter_map(|e| floor::Capability::of(e).map(|cap| (e, cap)))
        .collect();

    let placed;
    let reached = if world.late {
        placed = placed_reach(program, world);
        &placed
    } else {
        &world.reached
    };
    if reached.is_empty() {
        return out;
    }
    let unreached = crate::world::unreached(program, world);
    let hosts = match reached.iter().any(|r| r.2.has(Effect::Foreign)) {
        true => crate::sends::hosts_alone(program),
        false => Default::default(),
    };
    let on_device = |r: &Reach| {
        (world.fn_rows().get(r.0.index())).is_some_and(|f| hosts.contains(f.name.as_str()))
    };
    for r @ (_, module, e) in reached.iter().filter(|r| !unreached.contains(&r.0)) {
        for (effect, cap) in &rows {
            if e.has(*effect) && !(*effect == Effect::Foreign && on_device(r)) {
                add(module.as_deref(), *cap);
            }
        }
    }
    out
}

/// An instance's function, its module and its set, where the set holds an
/// effect that is a capability of the floor's; `None` where it holds none.
pub(crate) fn carrying(
    f: FnId,
    module: &Option<vyrn_frontend::ast::Name>,
    e: Effects,
) -> Option<Reach> {
    let carries = |x: &Effect| floor::Capability::of(*x).is_some() && e.has(*x);
    (Effect::ALL.iter().any(carries)).then(|| (f, module.clone(), e))
}

/// Judges `program` as the placer left it and returns the instances that carry
/// a capability, as [`crate::World::reached`] does. The placer judged before it placed, so a
/// release that only a placed row names (`World::late`) is in no judged set;
/// this analyzes the program again, lowers it with every row, and judges every
/// instance that builds.
fn placed_reach(program: &vyrn_frontend::ast::Program, world: &crate::World) -> Vec<Reach> {
    let world = crate::world::analyzed(program, world.ownership.record.clone(), false);
    let own = &world.ownership;
    let lowered = crate::lower_with(program, own);
    let mut bodies = Vec::new();
    let mut insts = Vec::new();
    for inst in lowered.instances.iter().filter(|i| !i.func.is_gen) {
        if let Ok(b) = crate::core::build(program, &world, inst) {
            bodies.push(b);
            insts.push(inst);
        }
    }
    let tops: Vec<(&str, &Body)> = (insts.iter().zip(&bodies))
        .map(|(i, b)| (i.func.name.as_str(), b))
        .collect();
    let mut fns = crate::Fns::lowered(&lowered);
    let places = crate::core::build_places(program, &lowered, own, &mut fns);
    judge_built(
        program,
        &lowered,
        own,
        &mut fns,
        &places,
        &tops,
        &[],
        &[],
        |_, reach, _, top, _| {
            (insts.iter().zip(&bodies).zip(top))
                .filter_map(|((i, b), at)| carrying(b.id?, &i.func.module, reach.effects[*at]))
                .collect()
        },
    )
    .0
}

/// The effect judgment over every instance of `program` that builds, judged
/// as the placer judges it: each instance with its set, and each call the
/// judgment could not attribute or answered with an empty set. A survey of a
/// corpus reads it (`vyrn-cli/tests/all/effects.rs`).
pub struct Survey<'p> {
    pub sets: Vec<(&'p crate::Instance<'p>, Effects)>,
    /// `(body, callee, line)` for every [`Callee::Unknown`] call.
    pub unknown: Vec<(String, String, usize)>,
    /// The same, for every [`Callee::Empty`] call.
    pub empty: Vec<(String, String, usize)>,
    /// How many calls through a function value were answered with bodies.
    pub through: usize,
    /// Per [`crate::core::Gap`] kind, how many instances did not build.
    pub gaps: std::collections::BTreeMap<&'static str, usize>,
}

/// Surveys `lowered`, the lowering of `program` under `world`'s ownership
/// ([`Survey`]).
pub fn survey<'p>(
    program: &'p vyrn_frontend::ast::Program,
    world: &crate::World,
    lowered: &'p crate::Lowered<'p>,
) -> Survey<'p> {
    let own = &world.ownership;
    let mut gaps = std::collections::BTreeMap::new();
    let mut built = Vec::new();
    for inst in &lowered.instances {
        match crate::core::build(program, world, inst) {
            Ok(b) => built.push((inst, b)),
            Err(g) => *gaps.entry(g.what).or_default() += 1,
        }
    }
    let tops: Vec<(&str, &Body)> = built
        .iter()
        .map(|(i, b)| (i.func.name.as_str(), b))
        .collect();
    let outside: Vec<Body> = (lowered.bodies.iter())
        .filter_map(|ob| crate::core::build_outside(program, world, ob).ok())
        .collect();
    let outside: Vec<&Body> = outside.iter().collect();
    let mut fns = crate::Fns::lowered(lowered);
    let places = crate::core::build_places(program, lowered, own, &mut fns);
    let said = |refs: &[&Body],
                calls: &[(usize, vyrn_frontend::ast::Name, usize)]|
     -> Vec<(String, String, usize)> {
        (calls.iter())
            .map(|(i, c, l)| {
                let body = refs
                    .get(*i)
                    .map_or("a body no call enters", |b| b.name.as_str());
                (body.to_string(), c.to_string(), *l)
            })
            .collect()
    };
    let (sets, unknown, empty, through) = judge_built(
        program,
        lowered,
        own,
        &mut fns,
        &places,
        &tops,
        &[],
        &outside,
        |judged, _, refs, top, _| {
            let sets = (built.iter().zip(top)).map(|((i, _), at)| (*i, judged.effects[*at]));
            let through = judged.through.len();
            (
                sets.collect(),
                said(refs, &judged.unknown),
                said(refs, &judged.empty),
                through,
            )
        },
    )
    .0;
    Survey {
        sets,
        unknown,
        empty,
        through,
        gaps,
    }
}

/// The judgment over bodies the caller built: `tops` holds each body with
/// the name a call spells it by, `served` each body the judgment memo
/// served, by its frames as last judged, and `outside` each body no call
/// enters, judged as one frame after every served one. `places` holds the
/// projection bodies ([`crate::core::build_places`]). The generic releases are built here, each
/// frame numbered in `fns` ([`crate::Fns::number`]), and `then` is given
/// every frame built in the order judged, `top[i]`, the frame index of
/// `tops[i]`'s own body, and `served_at[i]`, that of `served[i]`'s. Every
/// served frame comes after the last frame built.
///
/// `then` is also given a second judgment, `reach`, that no `test` or `bench`
/// body or lambda of one answers a call through a function value. The floor
/// reads it, because a lambda in a test is not in the artifact. It is the first
/// judgment itself when no call through a value reached such a frame.
///
/// Returns what `then` returns, the first judgment's [`StateUse`] of each
/// frame built, and the [`Ran`] a later judgment takes.
pub(crate) fn judge_built<R>(
    program: &vyrn_frontend::ast::Program,
    lowered: &crate::Lowered<'_>,
    own: &vyrn_frontend::own::Ownership,
    fns: &mut crate::Fns,
    places: &[crate::core::Projection<'_, '_>],
    tops: &[(&str, &Body)],
    served: &[(&str, &[Walked])],
    outside: &[&Body],
    then: impl FnOnce(&Judged, &Judged, &[&Body], &[usize], &[usize]) -> R,
) -> (R, HashMap<FnId, StateUse>, Ran) {
    let mut generic: Vec<(&str, Body)> = Vec::new();
    // Nor does a generic declared `release` until the placer writes the row
    // that calls it, so it is judged as written.
    let generic_release = |f: &vyrn_frontend::ast::Function| {
        !f.type_params.is_empty() && own.proto.is_release_fn(&f.name)
    };
    if program.functions.iter().any(generic_release) {
        let written = own.proto.as_written();
        for inst in crate::as_written(program, own, |_, f| generic_release(f)) {
            let built =
                crate::core::build_in(program, &inst, own, &written, fns, &mut Default::default());
            if let Ok(mut b) = built {
                fns.number(&mut b);
                generic.push((inst.func.name.as_str(), b));
            }
        }
    }
    // A lambda frame is keyed by its defining function, line and column, as
    // a lambda source is named.
    let mut refs: Vec<&Body> = Vec::new();
    let mut top: Vec<usize> = Vec::new();
    let mut lambda_frames: HashMap<(&str, (usize, usize)), Vec<usize>> = HashMap::new();
    for (name, b) in tops {
        for f in b.frames() {
            if std::ptr::eq(f, *b) {
                top.push(refs.len());
            } else if let Some(pos) = crate::core::lambda_at(&f.name) {
                lambda_frames
                    .entry((name, pos))
                    .or_default()
                    .push(refs.len());
            }
            refs.push(f);
        }
    }
    // The module-state initializer's lambdas are keyed under the empty
    // name.
    let mut state = crate::core::module_state_in(program, own, fns, &lowered.globals).ok();
    if let Some(b) = &mut state {
        fns.number(b);
    }
    for f in state.iter().flat_map(|b| b.frames()).skip(1) {
        if let Some(pos) = crate::core::lambda_at(&f.name) {
            lambda_frames.entry(("", pos)).or_default().push(refs.len());
        }
        refs.push(f);
    }
    let mut place_tops: HashMap<&str, Vec<usize>> = HashMap::new();
    // A projection has no instance but is a call by its own name in the core,
    // so it is judged too.
    let projected =
        (places.iter()).filter_map(|(p, b)| Some((p.func.name.as_str(), b.as_ref().ok()?)));
    let ids: Vec<String> = (places.iter())
        .map(|(p, _)| crate::core::projection_id(p.func))
        .collect();
    let mut own_ids = (places.iter().zip(&ids)).filter(|((_, b), _)| b.is_ok());
    for (name, b) in projected.chain(generic.iter().map(|(n, b)| (*n, b))) {
        place_tops.entry(name).or_default().push(refs.len());
        if let Some((_, id)) = own_ids.next() {
            place_tops.entry(id).or_default().push(refs.len());
        }
        for f in b.frames() {
            refs.push(f);
        }
    }
    // Each name's top frames, built then served, as one sorted list.
    let mut named: Vec<(&str, usize)> = (tops.iter().zip(&top))
        .map(|((name, _), at)| (*name, *at))
        .collect();
    let differs: HashSet<&str> = (program.functions.iter())
        .filter(|f| !f.type_params.is_empty())
        .filter(|f| f.type_bounds.iter().next().is_some() || f.writes_await())
        .map(|f| f.name.as_str())
        .collect();
    let built = walk_frames(&refs, &own.proto, &differs);
    let constants: HashSet<&str> = own.record.constants.iter().map(String::as_str).collect();
    let mut frames: Vec<&Walked> = built.iter().collect();
    let mut served_at: Vec<usize> = Vec::with_capacity(served.len());
    for (name, walked) in served {
        let at = frames.len();
        served_at.push(at);
        named.push((name, at));
        for (k, f) in walked.iter().enumerate().skip(1) {
            if let Some(pos) = crate::core::lambda_at(&f.name) {
                (lambda_frames.entry((name, pos)).or_default()).push(at + k);
            }
        }
        frames.extend(walked.iter());
    }
    let alone = walk_frames(outside, &own.proto, &differs);
    frames.extend(alone.iter());
    named.sort_by_key(|n| n.0);
    let at: Vec<usize> = named.iter().map(|n| n.1).collect();
    let mut by_name: HashMap<&str, &[usize]> = HashMap::with_capacity(named.len());
    let mut from = 0;
    for run in named.chunk_by(|a, b| a.0 == b.0) {
        by_name.insert(run[0].0, &at[from..from + run.len()]);
        from += run.len();
    }
    // Each instance by its own name too, for a call that says which it runs.
    for (k, (_, i)) in named.iter().enumerate() {
        let own = frames[*i].name.as_str();
        by_name.entry(own).or_insert(&at[k..=k]);
    }
    let mut impl_methods: HashMap<&str, Vec<usize>> = HashMap::new();
    for im in &program.impls {
        for m in im.methods.iter().chain(im.places.iter()) {
            if let Some(mangled) = im.member(&m.name) {
                if let Some(idx) = by_name.get(mangled.as_str()) {
                    impl_methods
                        .entry(m.name.as_str())
                        .or_default()
                        .extend(idx.iter().copied());
                }
            }
        }
    }
    let decls = own.proto.types();
    let pure = PureNames::new(decls);
    let externs: std::collections::BTreeMap<&str, Effects> = (program.functions.iter())
        .chain(program.intrinsics())
        .filter_map(|f| Some((f.name.as_str(), declared(f)?)))
        .collect();
    let mut resolve = |name: &str| -> Callee<'_> {
        if let Some(e) = atom(name) {
            return Callee::Atom(e.set());
        }
        if let Some(&e) = externs.get(name) {
            return Callee::Atom(e);
        }
        if let Some(idx) = by_name.get(name) {
            return Callee::Bodies(Cow::Borrowed(idx));
        }
        if let Some(idx) = impl_methods.get(name) {
            return Callee::Dispatched(Cow::Borrowed(idx));
        }
        // A projection dispatched by name.
        if let Some(idx) = place_tops.get(name) {
            return Callee::Dispatched(Cow::Borrowed(idx));
        }
        // A program function with no judged body runs no body here: a generic
        // only a `test` body reaches. It waits where it writes `await`.
        if let Some(f) = program.functions.iter().find(|f| f.name == name) {
            return match awaits(f) {
                true => Callee::Atom(Effects::of(Effect::Waits)),
                false => Callee::Pure,
            };
        }
        if pure.contains(name) {
            return Callee::Pure;
        }
        Callee::Unknown
    };
    let stored = &own.record.stored;
    let outside: HashSet<&str> = lowered.bodies.iter().map(|b| b.name.as_str()).collect();
    let (skip, hit) = (std::cell::Cell::new(false), std::cell::Cell::new(false));
    // Whether the lambda frame `i` takes what the `fn` type `ty` does. A generic
    // function's lambda has one signature and a frame for each instance, whose own
    // parameters stand after its captures. A served frame has no body to ask.
    let takes = |i: usize, ty: &Type| {
        let (Some(b), Type::Fn(want, _)) = (refs.get(i), ty) else {
            return true;
        };
        let own = b.params.len().saturating_sub(want.len());
        b.params[own..].iter().zip(want).all(|(p, w)| {
            let plain = |t: &Type| vyrn_frontend::types::normalize_fn_sig(t, decls);
            vyrn_frontend::checker::fn_sigs_match(&plain(&b.names[p.index()].ty), &plain(w))
        })
    };
    let mut through = |ty: &Type| -> Callee<'_> {
        let ty = &vyrn_frontend::types::resolve(ty, decls);
        if !matches!(ty, Type::Fn(..)) {
            return Callee::Unknown;
        }
        let mut idx: Vec<usize> = Vec::new();
        for src in stored.every_source() {
            if !vyrn_frontend::checker::fn_sigs_match(&src.sig, ty) {
                continue;
            }
            if let Some(n) = &src.named {
                if let Some(i) = by_name.get(n.as_str()) {
                    idx.extend(i.iter().copied());
                }
            }
            if let Some(l) = &src.lambda {
                let out = outside.contains(l.defined_in.as_str());
                hit.set(hit.get() || out);
                if out && skip.get() {
                    continue;
                }
                if let Some(i) = lambda_frames.get(&(l.defined_in.as_str(), (l.line, l.col))) {
                    idx.extend(i.iter().copied().filter(|i| takes(*i, ty)));
                }
            }
        }
        idx.sort_unstable();
        idx.dedup();
        if idx.is_empty() {
            Callee::Empty
        } else {
            Callee::Bodies(Cow::Owned(idx))
        }
    };
    // No task stores into module state declared without `mut`, so no wait does.
    let globals: Vec<&str> = (program.globals.iter())
        .filter(|g| g.mutable)
        .map(|g| g.name.as_str())
        .collect();
    let doors: Vec<usize> = (program.functions.iter())
        .filter(|f| f.is_export_extern)
        .filter_map(|f| by_name.get(f.name.as_str()))
        .flat_map(|idx| idx.iter().copied())
        .collect();
    let judged = judge(
        &frames,
        (&globals, &constants),
        &doors,
        &mut resolve,
        &mut through,
    );
    let reach = hit.get().then(|| {
        skip.set(true);
        judge(
            &frames,
            (&globals, &constants),
            &doors,
            &mut resolve,
            &mut through,
        )
    });
    let r = then(
        &judged,
        reach.as_ref().unwrap_or(&judged),
        &refs,
        &top,
        &served_at,
    );
    (
        r,
        judged.into_state_uses(&refs, &program.instance_state),
        Ran(()),
    )
}

/// Shows that [`judge_built`] judged the bodies being placed: only it makes
/// one, so a judgment that takes one runs after the effect judgment.
pub(crate) struct Ran(());
