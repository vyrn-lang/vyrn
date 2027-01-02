//! Which arrays a call copies to a device: each kernel run copies every array the kernel reads,
//! except one the device holds. `vyrn why --cost` prints them at the call.
//!
//! No type and no function of std is named here. A run is a call of an intrinsic of
//! [`Spec::Kernels`], and a function runs a kernel where it passes its own `fn` parameter to one.
//! A device holds the arrays of a type whose release calls an intrinsic of [`Spec::Away`].

use crate::World;
use vyrn_frontend::ast::{Bound, Expr, FnId, NodeId, NodeSet, Program, Type};
use vyrn_frontend::core::{Arg, Body, Name, Place, Rhs, St, Target, Val};
use vyrn_frontend::hash::{QuickMap, QuickSet};
use vyrn_frontend::prelude::{intrinsic_op, Away, Spec};
use vyrn_frontend::project::{walk_bare, walk_block};
use vyrn_frontend::types;

#[derive(Default)]
pub struct Sends {
    /// The functions that run a `fn` parameter as a kernel.
    run: QuickSet<FnId>,
    /// The parameters of a function that a kernel it runs reads, by position.
    read: QuickMap<FnId, Vec<usize>>,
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

/// The type a call passes to a translator, if any: the first type argument of the intrinsic it
/// calls, which no parameter of it names.
pub fn given(solved: &[(String, Bound)]) -> Option<&Type> {
    solved.first()?.1.ty().filter(|t| !matches!(t, Type::Never))
}

/// The translators `b` names for the turns of a loop ([`Spec::DeviceTurns`]), each with the type
/// passed to it and the function that hosts its device.
pub fn translators(b: &Body) -> impl Iterator<Item = (&str, Option<&Type>, &str)> {
    vyrn_frontend::core::rows(&b.stmts)
        .filter_map(|(s, _)| call(s))
        .filter_map(|r| match r {
            Rhs::Call {
                callee,
                targets,
                solved,
                ..
            } if intrinsic(callee, |s| matches!(s, Spec::DeviceTurns)) => {
                match targets.as_slice() {
                    [Target::Fn(with), Target::Fn(host)] => {
                        Some((with.as_str(), given(solved), host.as_str()))
                    }
                    _ => None,
                }
            }
            _ => None,
        })
}

/// Whether an intrinsic takes the host of a device last.
const HOSTED: fn(&Spec) -> bool = |s| {
    matches!(
        s,
        Spec::Kernels | Spec::DeviceTurns | Spec::Away(Away::Send | Away::Ask)
    )
};

/// The functions `b` names as the host of a device: what its intrinsics take last.
pub fn hosts(b: &Body) -> impl Iterator<Item = &str> {
    vyrn_frontend::core::rows(&b.stmts)
        .filter_map(|(s, _)| call(s))
        .filter_map(|r| match r {
            Rhs::Call {
                callee, targets, ..
            } if intrinsic(callee, HOSTED) => match targets.last() {
                Some(Target::Fn(host)) => Some(host.as_str()),
                _ => None,
            },
            _ => None,
        })
}

/// The functions the program names as the host of a device and nowhere else, and what only they
/// call. Only a device calls such a host, so a module that has no device holds no code of it.
///
/// It reads the source, because a check builds no body of a std module.
pub(crate) fn hosts_alone(program: &Program) -> QuickSet<String> {
    let fns: QuickSet<&str> = program.functions.iter().map(|f| f.name.as_str()).collect();
    let mut hosts = NodeSet::default();
    // Each function named: by which one, and where.
    let mut named: Vec<(Option<&str>, String, NodeId)> = Vec::new();
    let mut read = |of, e: &mut Expr| match e {
        Expr::Var { name, .. } | Expr::Call { name, .. } if fns.contains(name.as_str()) => {
            let name = name.clone();
            named.push((of, name, e.id()));
        }
        Expr::Call { name, args, .. } if intrinsic(name, HOSTED) => {
            hosts.extend(args.last().map(Expr::id));
        }
        _ => {}
    };
    let members = (program.impls.iter()).flat_map(|i| i.methods.iter().chain(&i.places));
    for f in program.functions.iter().chain(members) {
        if let Some(b) = f.body.written() {
            walk_block(&mut b.clone(), &mut |e| read(Some(f.name.as_str()), e));
        }
    }
    for t in program.tests.iter().chain(&program.benches) {
        walk_block(&mut t.body.clone(), &mut |e| read(None, e));
    }
    let predicates = program
        .type_decls
        .iter()
        .filter_map(|t| t.predicate.as_deref());
    for e in (program.globals.iter().map(|g| &g.init)).chain(predicates) {
        walk_bare(&mut e.clone(), &mut |e| read(None, e));
    }
    let mut alone: QuickSet<String> = QuickSet::default();
    loop {
        let covered = |(of, _, at): &(Option<&str>, String, NodeId)| {
            hosts.contains(at) || of.is_some_and(|f| alone.contains(f))
        };
        let open: QuickSet<&str> = (named.iter())
            .filter(|n| !covered(n))
            .map(|n| n.1.as_str())
            .collect();
        let more: Vec<String> = (named.iter())
            .map(|n| &n.1)
            .filter(|n| !open.contains(n.as_str()) && !alone.contains(*n))
            .cloned()
            .collect();
        if more.is_empty() {
            return alone;
        }
        alone.extend(more);
    }
}

/// Makes `program` one for a web page, which gives the functions of the foreign libraries `given` and of
/// no other ([`vyrn_frontend::ast::Host::no_device`]).
pub fn place_in_page(program: &mut Program, given: &[String]) {
    let calls: Vec<&str> = (program.functions.iter())
        .filter(|f| (f.foreign.as_ref()).is_some_and(|c| !given.contains(&c.library)))
        .map(|f| f.name.as_str())
        .collect();
    // Few programs call C, and the hosts are found by a walk of every body.
    program.host.no_device = !calls.is_empty() && {
        let hosts = hosts_alone(program);
        calls.iter().any(|f| hosts.contains(*f))
    };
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
                || world.called(r).is_some_and(|f| self.run.contains(&f)))
    }

    /// The names a kernel run under the call `r` reads.
    fn read_at(&self, world: &World, r: &Rhs) -> Vec<Name> {
        let Rhs::Call { args, targets, .. } = r else {
            return Vec::new();
        };
        let mut at = Vec::new();
        if let Some(read) = world.called(r).and_then(|f| self.read.get(&f)) {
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
            (world.instances_of(f).chain([f])).any(|f| world.body_at(f).is_some_and(away))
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
