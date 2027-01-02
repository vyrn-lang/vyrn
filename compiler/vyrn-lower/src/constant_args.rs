//! The parameters that every call of a program gives one constant, such as an option each
//! call leaves at its default. An emitter reads such a parameter as the constant
//! ([`World::emitted_at`]), so what only another value reaches is not in the module.
//!
//! Every parameter starts as open. A call that gives it a constant fixes it, and a call that
//! gives it another value, or one no row here shows to be constant, settles it as varying. An
//! argument that is itself a parameter is what that one is, so the answer is the greatest
//! that all calls agree with. Sound by induction on a run's steps: the first call that broke
//! it would be one of these rows.

use vyrn_frontend::ast::{Capability, FnId, Type};
use vyrn_frontend::core::{rows, Arg, Body, Callee, Ctor, Name, Place, Rhs, St, Target, Val};
use vyrn_frontend::hash::{QuickMap, QuickSet};
use vyrn_frontend::types::resolved;

use crate::decide::{assigned, constant, Const};
use crate::World;

/// What the calls read so far give a parameter.
#[derive(Debug, Clone, PartialEq)]
enum Given {
    Open,
    Fixed(Const),
    Varies,
}

/// The constant of each parameter that has one, by function and position.
pub(crate) type Fixed = QuickMap<FnId, Vec<(Name, Const)>>;

/// What a name of a frame is: the one value it is ever given, a parameter, or neither.
enum Source<'b> {
    Once(&'b Rhs),
    Param(FnId, usize),
    Other,
}

struct Call<'b> {
    frame: usize,
    to: FnId,
    args: &'b [(Arg, Capability)],
}

pub(crate) fn fixed(world: &World) -> Fixed {
    if world.facts.is_none() {
        return Fixed::default();
    }
    let source = |f: FnId| {
        world.fn_rows()[f.index()]
            .generic
            .as_ref()
            .map_or(f, |g| g.0)
    };
    let runs = |f: FnId| !world.unreached.contains(&source(f));
    let bodies: Vec<(FnId, &Body)> = (world.bodies.iter())
        .filter(|(f, _)| runs(**f))
        .filter_map(|(f, s)| Some((*f, &s.as_ref()?.body)))
        .collect();
    let mut open = open(world, &bodies, runs);
    if open.is_empty() {
        return Fixed::default();
    }

    let mut frames = Vec::new();
    let mut calls = Vec::new();
    for (f, body) in &bodies {
        for (i, b) in body.frames().enumerate() {
            let before = calls.len();
            for rhs in made(b) {
                let Rhs::Call { args, .. } = rhs else {
                    continue;
                };
                if let Some(to) = world.called(rhs).filter(|to| open.contains_key(to)) {
                    let frame = frames.len();
                    calls.push(Call { frame, to, args });
                }
            }
            if calls.len() > before {
                frames.push(sources(b, (i == 0).then_some(*f)));
            }
        }
    }

    // A parameter goes from open to fixed to varying and never back, so the turns end.
    loop {
        let mut settled = true;
        for c in &calls {
            for (i, (arg, cap)) in c.args.iter().enumerate() {
                if open[&c.to][i] == Given::Varies {
                    continue;
                }
                let given = match arg {
                    _ if *cap == Capability::Modify => Given::Varies,
                    Arg::Val(v) => value(world, &frames[c.frame], v, &open),
                    Arg::Place(Place::Name(n)) => {
                        value(world, &frames[c.frame], &Val::Name(*n), &open)
                    }
                    Arg::Place(_) => Given::Varies,
                };
                let of = &mut open.get_mut(&c.to).expect("a call to an open function")[i];
                let met = match (&*of, given) {
                    (_, Given::Open) => continue,
                    (Given::Open, g) => g,
                    (Given::Fixed(a), Given::Fixed(b)) if *a == b => continue,
                    _ => Given::Varies,
                };
                (*of, settled) = (met, false);
            }
        }
        if settled {
            break;
        }
    }

    let mut out = Fixed::default();
    for (f, body) in bodies {
        let Some(given) = open.get(&f) else { continue };
        let of: Vec<(Name, Const)> = (body.params.iter().zip(given))
            .filter_map(|(n, g)| match g {
                Given::Fixed(c) => Some((*n, c.clone())),
                _ => None,
            })
            .collect();
        if !of.is_empty() {
            out.insert(f, of);
        }
    }
    out
}

/// Every function with each of its parameters open, where the rows of `bodies` show every
/// call of it.
fn open(
    world: &World,
    bodies: &[(FnId, &Body)],
    runs: impl Fn(FnId) -> bool,
) -> QuickMap<FnId, Vec<Given>> {
    let rows = world.fn_rows();
    let generic: QuickSet<FnId> = rows
        .iter()
        .filter_map(|r| Some(r.generic.as_ref()?.0))
        .collect();
    // A value of a function calls it with what no row shows, and so does a fork.
    let mut hidden: QuickSet<FnId> = (world.ownership.record.stored.every_source())
        .filter_map(|s| world.fn_id(s.named.as_deref()?))
        .collect();
    for (_, body) in bodies {
        for rhs in body.frames().flat_map(made) {
            let targets = match rhs {
                Rhs::Call { targets, .. } => targets.as_slice(),
                Rhs::Make(Ctor::Closure(t), _) => std::slice::from_ref(t),
                _ => continue,
            };
            hidden.extend(targets.iter().filter_map(|t| match t {
                Target::Fn(f) => world.fn_id(f),
                _ => None,
            }));
            if let Rhs::Call {
                kind: kind @ Callee::Fork(_),
                ..
            } = rhs
            {
                if let Callee::Fn(f) = kind.run() {
                    hidden.insert(f);
                }
            }
        }
    }
    // A caller without a body here is a module-state initializer or a rule of a type.
    let decls = world.ownership.proto.types();
    let takes_fn = |b: &Body| {
        (b.params.iter()).any(|n| matches!(&*resolved(&b.names[n.index()].ty, decls), Type::Fn(..)))
    };
    let shown = |f: &FnId| generic.contains(f) || matches!(world.bodies.get(f), Some(Some(_)));
    (bodies.iter())
        .filter(|(f, body)| {
            let of = rows[f.index()].generic.as_ref().map_or(*f, |g| g.0);
            !body.params.is_empty()
                && world.called_only.contains(&of)
                && !hidden.contains(&of)
                && !takes_fn(body)
                && world.callers(of).iter().filter(|c| runs(**c)).all(shown)
        })
        .map(|(f, body)| (*f, vec![Given::Open; body.params.len()]))
        .collect()
}

/// The right-hand side of each row of `b`.
fn made(b: &Body) -> impl Iterator<Item = &Rhs> {
    rows(&b.stmts).filter_map(|(s, _)| match s {
        St::Let(_, rhs) | St::Do { rhs, .. } => Some(rhs),
        _ => None,
    })
}

/// What each name of `b` is. Its parameters are those of `f`, if it has one.
fn sources(b: &Body, f: Option<FnId>) -> Vec<Source<'_>> {
    let mut out: Vec<Source> = b.names.iter().map(|_| Source::Other).collect();
    let mut times = vec![0u32; b.names.len()];
    for s in &b.stmts {
        assigned(s, &mut |n| times[n.index()] += 1);
    }
    for (s, _) in rows(&b.stmts) {
        if let St::Let(n, rhs) = s {
            if times[n.index()] == 1 {
                out[n.index()] = Source::Once(rhs);
            }
        }
    }
    for (i, n) in b.params.iter().enumerate() {
        out[n.index()] = match f {
            Some(f) if times[n.index()] == 0 => Source::Param(f, i),
            _ => Source::Other,
        };
    }
    out
}

fn value(world: &World, frame: &[Source], v: &Val, open: &QuickMap<FnId, Vec<Given>>) -> Given {
    let fixed = |c: Option<Const>| c.map_or(Given::Varies, Given::Fixed);
    let Val::Name(n) = v else {
        return fixed(constant(v));
    };
    match &frame[n.index()] {
        Source::Param(f, i) => open.get(f).map_or(Given::Varies, |of| of[*i].clone()),
        Source::Other => Given::Varies,
        // A `Let` reads names bound before it, so this ends.
        Source::Once(rhs) => match rhs {
            Rhs::Val(v) => value(world, frame, v, open),
            Rhs::Read(Place::Name(n)) => value(world, frame, &Val::Name(*n), open),
            Rhs::Read(Place::Global(g)) => fixed(world.constants.get(g).cloned()),
            Rhs::Call {
                callee,
                args,
                kind: Callee::Ctor,
                ..
            } if args.is_empty() => Given::Fixed(Const::Member(callee.clone())),
            Rhs::Call {
                args,
                kind: Callee::Proven,
                ..
            } => match args.as_slice() {
                [(Arg::Val(v), _)] => match value(world, frame, v, open) {
                    // Any other constant may have another form in the type of the rule.
                    g @ (Given::Fixed(Const::Text(_)) | Given::Open) => g,
                    _ => Given::Varies,
                },
                _ => Given::Varies,
            },
            _ => Given::Varies,
        },
    }
}
