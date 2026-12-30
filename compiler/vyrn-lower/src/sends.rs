//! Which arrays a call copies to a device: each kernel run copies every array the kernel reads,
//! except one the device holds. `vyrn why --cost` prints them at the call.
//!
//! No type and no function of std is named here. A run is a call of an intrinsic of
//! [`Spec::Kernels`], and a function runs a kernel where it passes its own `fn` parameter to one.
//! A device holds the arrays of a type whose release calls an intrinsic of [`Spec::Away`].

use crate::World;
use std::collections::{HashMap, HashSet};
use vyrn_frontend::ast::{FnId, Type};
use vyrn_frontend::core::{Arg, Body, Name, Place, Rhs, St, Target, Val};
use vyrn_frontend::prelude::{intrinsic_op, Spec};
use vyrn_frontend::types;

#[derive(Default)]
pub struct Sends {
    /// The functions that run a `fn` parameter as a kernel.
    run: HashSet<FnId>,
    /// The parameters of a function that a kernel it runs reads, by position.
    read: HashMap<FnId, Vec<usize>>,
}

/// The call `s` makes, if any.
fn call(s: &St) -> Option<&Rhs> {
    match s {
        St::Let(_, rhs @ Rhs::Call { .. })
        | St::Do {
            rhs: rhs @ Rhs::Call { .. },
            ..
        } => Some(rhs),
        _ => None,
    }
}

pub(crate) fn calls_intrinsic(b: &Body, is: fn(&Spec) -> bool) -> bool {
    vyrn_frontend::core::rows(&b.stmts)
        .filter_map(|(s, _)| call(s))
        .any(|r| matches!(r, Rhs::Call { callee, .. } if intrinsic(callee, is)))
}

fn intrinsic(callee: &str, is: fn(&Spec) -> bool) -> bool {
    intrinsic_op(callee).is_some_and(|o| is(&o.spec))
}

/// The translators `b` names for the turns of a loop ([`Spec::DeviceTurns`]).
pub fn translators(b: &Body) -> impl Iterator<Item = &str> {
    vyrn_frontend::core::rows(&b.stmts)
        .filter_map(|(s, _)| call(s))
        .filter_map(|r| match r {
            Rhs::Call {
                callee, targets, ..
            } if intrinsic(callee, |s| matches!(s, Spec::DeviceTurns)) => {
                match targets.as_slice() {
                    [Target::Fn(with)] => Some(with.as_str()),
                    _ => None,
                }
            }
            _ => None,
        })
}

/// The name an argument reads, or reads a part of.
fn named(a: &Arg) -> Option<Name> {
    match a {
        Arg::Val(Val::Name(n)) => Some(*n),
        Arg::Place(p) => {
            let mut p = p;
            loop {
                match p {
                    Place::Name(n) => return Some(*n),
                    Place::Field(of, _) => p = of,
                    _ => return None,
                }
            }
        }
        _ => None,
    }
}

impl Sends {
    /// Whether the program runs no kernel on an array.
    pub fn is_empty(&self) -> bool {
        self.run.is_empty()
    }

    pub fn of(world: &World) -> Sends {
        let mut out = Sends::default();
        let bodies: Vec<_> = (0..world.fn_rows().len())
            .map(FnId::nth)
            .filter_map(|id| Some((id, world.body_at(id)?)))
            .collect();
        if !(bodies.iter()).any(|(_, b)| calls_intrinsic(b, |s| matches!(s, Spec::Kernels))) {
            return out;
        }
        let mut more = true;
        while more {
            more = false;
            for (id, b) in &bodies {
                for r in vyrn_frontend::core::rows(&b.stmts).filter_map(|(s, _)| call(s)) {
                    let Rhs::Call { targets, .. } = r else {
                        continue;
                    };
                    let passes = targets.iter().any(|t| matches!(t, Target::Param(..)));
                    if passes && out.runs(world, r) {
                        more |= out.run.insert(*id);
                    }
                    for n in out.read_at(world, r) {
                        let Some(at) = b.params.iter().position(|p| *p == n) else {
                            continue;
                        };
                        let read = out.read.entry(*id).or_default();
                        if !read.contains(&at) {
                            read.push(at);
                            more = true;
                        }
                    }
                }
            }
        }
        out
    }

    /// Whether the call `r` runs a function it passes as a kernel.
    fn runs(&self, world: &World, r: &Rhs) -> bool {
        matches!(r, Rhs::Call { callee, .. }
            if intrinsic(callee, |s| matches!(s, Spec::Kernels))
                || world.summaries().runs(r).is_some_and(|f| self.run.contains(&f)))
    }

    /// The names a kernel run under the call `r` reads.
    fn read_at(&self, world: &World, r: &Rhs) -> Vec<Name> {
        let Rhs::Call { args, targets, .. } = r else {
            return Vec::new();
        };
        let mut at = Vec::new();
        if let Some(read) = world.summaries().runs(r).and_then(|f| self.read.get(&f)) {
            at.extend(read.iter().copied());
        }
        if self.runs(world, r) {
            // A call passes what its lambdas capture after its own arguments.
            let captured: usize = (targets.iter())
                .map(|t| match t {
                    Target::Lambda(_, held, ..) => held.len(),
                    _ => 0,
                })
                .sum();
            at.extend(args.len().saturating_sub(captured)..args.len());
        }
        at.sort_unstable();
        at.dedup();
        (at.iter())
            .filter_map(|i| named(&args.get(*i)?.0))
            .collect()
    }

    /// The names whose arrays the row `s` of `body` copies to a device, once per kernel it runs.
    pub fn copied(&self, world: &World, body: &Body, s: &St) -> Vec<Name> {
        let mut out = call(s).map_or(Vec::new(), |r| self.read_at(world, r));
        out.retain(|n| copies(world, &body.names[n.index()].ty));
        out.dedup();
        out
    }
}

/// Whether a value of `ty` has an array no device holds.
fn copies(world: &World, ty: &Type) -> bool {
    let proto = &world.ownership.proto;
    let forgets = |f: &String| {
        let away = |b| calls_intrinsic(b, |s| matches!(s, Spec::Away(_)));
        world.fn_id(f).is_some_and(|f| {
            (world.summaries().instances_of(f).chain([f]))
                .any(|f| world.body_at(f).is_some_and(away))
        })
    };
    if proto.declares_release(ty).is_some() && proto.declared_releases(ty).iter().any(forgets) {
        return false;
    }
    match types::record_fields(ty, proto.types()) {
        Some(fields) => fields.iter().any(|f| copies(world, &f.ty)),
        None => types::resolve(ty, proto.types()).is_seq(),
    }
}
