//! Where each function runs: on the machine a translator of the program writes for, on the CPU,
//! or on both. The editor shows it above the function.
//!
//! No type, function or machine is named here. A function runs on another machine if the program
//! passes it to an intrinsic of [`Spec::Translated`], directly or through functions that pass
//! their own parameter on, and so does everything it calls. The words for the machine are the
//! library's: the annotation on its translator.

use crate::lanes::{Devices, Translator};
use crate::World;
use std::collections::{BTreeMap, BTreeSet};
use vyrn_frontend::ast::{Expr, FnId, Name as Text, Program, Type};
use vyrn_frontend::core::{Body, Callee, Ctor, Name, Rhs, St, Target, Use, Val};
use vyrn_frontend::hash::{QuickMap, QuickSet};
use vyrn_frontend::prelude::{intrinsic_op, Spec};
use vyrn_frontend::symbols::FnNote;

/// A `fn` parameter, by its body and its place among the body's `fn` parameters.
type Taken = (FnId, usize);

/// A function handed to a translator: which one, as what, and through which translator.
struct Handed {
    of: FnId,
    role: Option<Role>,
    via: Vec<Translator>,
}

#[derive(Clone)]
enum Role {
    /// The parameter of the function it is passed to.
    As(String),
    /// The function with the loop that calls it on a device's lanes.
    Loop(String),
}

#[derive(Default)]
struct Flow {
    /// The parameters a translator gets.
    translated: QuickMap<Taken, Vec<Translator>>,
    /// The parameters called or kept as an ordinary function.
    called: QuickSet<Taken>,
}

/// What a call does with one function it passes.
enum Does {
    /// A translator gets it. The library may call it too: a kernel whose check failed runs again
    /// on the CPU, which finds the line.
    Translates(Vec<Translator>),
    Calls,
    /// It asks about the function, or hands it to a device beside its translation.
    Neither,
}

/// The place of `n` among the `fn` parameters of `b`.
fn nth_fn(b: &Body, n: Name) -> Option<usize> {
    fns(b).position(|p| p == n)
}

fn fns(b: &Body) -> impl Iterator<Item = Name> + '_ {
    let is_fn = |n: &Name| matches!(b.names[n.index()].ty, Type::Fn(..));
    b.params.iter().copied().filter(is_fn)
}

/// The parameters of `b` that `t` is or captures.
fn params(b: &Body, t: &Target, out: &mut Vec<Name>) {
    let known = |source: &str| fns(b).find(|n| b.names[n.index()].source == source);
    match t {
        Target::Param(n, _) => out.push(*n),
        Target::Lambda(_, captures, ..) => {
            out.extend(captures.iter().filter_map(|(source, _)| known(source)));
        }
        Target::Value(source) => out.extend(known(source)),
        Target::Fn(_) => {}
    }
}

/// The functions `t` is or captures.
fn functions(world: &World, t: &Target, out: &mut Vec<FnId>) {
    match t {
        Target::Fn(name) => out.extend(world.fn_id(name)),
        Target::Lambda(name, _, _, fns) => {
            out.extend(world.fn_id(name));
            fns.iter().for_each(|(_, t)| functions(world, t, out));
        }
        Target::Param(..) | Target::Value(_) => {}
    }
}

fn right_side(s: &St) -> Option<&Rhs> {
    match s {
        St::Let(_, rhs) | St::Do { rhs, .. } => Some(rhs),
        _ => None,
    }
}

impl Flow {
    /// What the call `r` does with its `k`th function.
    fn does(&self, world: &World, r: &Rhs, k: usize) -> Does {
        let Rhs::Call {
            callee,
            targets,
            solved,
            ..
        } = r
        else {
            return Does::Calls;
        };
        if let Some(op) = intrinsic_op(callee) {
            return match (&op.spec, k, targets.get(1)) {
                (Spec::Translated, 0, Some(Target::Fn(with))) => {
                    let given = crate::sends::given(solved).cloned();
                    Does::Translates(vec![(with.clone(), given)])
                }
                (Spec::Translated | Spec::Translates | Spec::Kernels | Spec::DeviceTurns, ..) => {
                    Does::Neither
                }
                _ => Does::Calls,
            };
        }
        let Some(f) = world.called(r) else {
            return Does::Calls;
        };
        match self.translated.get(&(f, k)) {
            Some(via) => Does::Translates(via.clone()),
            None if self.called.contains(&(f, k)) => Does::Calls,
            None => Does::Neither,
        }
    }

    fn of(world: &World, bodies: &[(FnId, &Body)]) -> Flow {
        let mut out = Flow::default();
        for (id, b) in bodies {
            for (s, _) in vyrn_frontend::core::rows(&b.stmts) {
                let mut own = Vec::new();
                if let Some(r) = right_side(s) {
                    passed(r).for_each(|(_, t)| params(b, t, &mut own));
                }
                s.operands(&mut |v, how| {
                    if let Val::Name(n) = v {
                        if how != Use::Release && !own.contains(n) {
                            out.called.extend(nth_fn(b, *n).map(|k| (*id, k)));
                        }
                    }
                });
            }
        }
        loop {
            let mut more = false;
            for (id, b) in bodies {
                for r in vyrn_frontend::core::rows(&b.stmts).filter_map(|(s, _)| right_side(s)) {
                    for (k, t) in passed(r) {
                        let mut own = Vec::new();
                        params(b, t, &mut own);
                        if own.is_empty() {
                            continue;
                        }
                        let (via, called) = match out.does(world, r, k) {
                            Does::Translates(via) => (via, false),
                            Does::Calls => (Vec::new(), true),
                            Does::Neither => continue,
                        };
                        for at in own.into_iter().filter_map(|n| Some((*id, nth_fn(b, n)?))) {
                            more |= called && out.called.insert(at);
                            for v in &via {
                                let known = out.translated.entry(at).or_default();
                                if !known.contains(v) {
                                    known.push(v.clone());
                                    more = true;
                                }
                            }
                        }
                    }
                }
            }
            if !more {
                return out;
            }
        }
    }
}

/// The functions `r` passes or keeps, each with its place.
fn passed(r: &Rhs) -> impl Iterator<Item = (usize, &Target)> {
    let targets = match r {
        Rhs::Call {
            kind: Callee::Bound,
            ..
        } => &[],
        Rhs::Call { targets, .. } => targets.as_slice(),
        Rhs::Make(Ctor::Closure(t), _) => std::slice::from_ref(t),
        _ => &[],
    };
    targets.iter().enumerate()
}

/// The calls of each loop of `b` whose turns may be lanes of a device, with their translators.
fn turns<'b>(
    world: &World,
    devices: &Devices,
    b: &'b Body,
) -> Vec<(Vec<&'b Rhs>, Vec<Translator>)> {
    (vyrn_frontend::core::rows(&b.stmts))
        .filter_map(|(s, _)| match s {
            St::Loop {
                body,
                lanes: Some(lanes),
                ..
            } => {
                let via = devices.runs(world, b, *lanes).into_iter().map(|(_, w)| w);
                let calls = vyrn_frontend::core::rows(body).filter_map(|(s, _)| right_side(s));
                Some((calls.collect(), via.collect()))
            }
            _ => None,
        })
        .filter(|(_, via): &(_, Vec<_>)| !via.is_empty())
        .collect()
}

/// What the translator `with` calls its machine: the first text of an annotation on it whose
/// record the module of the code it reads declares.
fn machine(program: &Program, with: &str) -> Option<String> {
    let f = program.functions.iter().find(|f| f.name == with)?;
    let module = |name: &str| {
        let d = program.type_decls.iter().find(|d| d.name == name)?;
        d.module.as_deref()
    };
    let Type::Named(code) = &f.params.first()?.ty else {
        return None;
    };
    let home = module(code)?;
    (f.annotations.iter())
        .filter(|a| module(a.name()) == Some(home))
        .find_map(|a| match &a.expr {
            Expr::StructLit { fields, .. } => match &fields.first()?.1 {
                Expr::Str(text, _) => Some(text.clone()),
                _ => None,
            },
            _ => None,
        })
}

/// The first three of `all`, and how many more there are.
fn list(all: &[String]) -> String {
    match all.len() {
        0..=3 => all.join(", "),
        n => format!("{} and {} more", all[..3].join(", "), n - 3),
    }
}

/// The parts of the type passed to a translator: itself, or each part of a tuple.
fn parts(t: &Type) -> Vec<&Type> {
    match t {
        Type::Record(fs) if vyrn_frontend::ast::positional(fs) => {
            fs.iter().map(|f| &f.ty).collect()
        }
        t => vec![t],
    }
}

/// Where each function of the program's modules runs that a translator gets, or that such a
/// function calls. A function that runs on the CPU alone has no note.
pub fn notes(program: &Program, world: &World) -> Vec<FnNote> {
    let ids = (0..world.fn_rows().len()).map(FnId::nth);
    let bodies: Vec<(FnId, &Body)> = ids.filter_map(|i| Some((i, world.body_at(i)?))).collect();
    let is = |s: &Spec| matches!(s, Spec::Translated | Spec::DeviceTurns);
    let translates = |b: &Body| crate::sends::calls_intrinsic(b, is);
    if !bodies.iter().any(|(_, b)| translates(b)) {
        return Vec::new();
    }
    let flow = Flow::of(world, &bodies);
    let speech = |from: Option<&Text>| {
        let from = from.map(|m| m.to_string());
        move |b: &Body, name: &str| b.spellings.speech(from.as_deref()).name(name)
    };
    let named = |id: FnId| {
        let rows = world.fn_rows();
        let of = rows[id.index()].generic.as_ref().map_or(id, |g| g.0);
        rows[of.index()].name.clone()
    };

    let devices = Devices::of(world);

    // Each function's ordinary uses, and what the program hands to a translator.
    let mut uses: QuickMap<FnId, Vec<FnId>> = QuickMap::default();
    let mut handed: Vec<Handed> = Vec::new();
    for (id, b) in &bodies {
        let out = uses.entry(*id).or_default();
        let turns = turns(world, &devices, b);
        for r in vyrn_frontend::core::rows(&b.stmts).filter_map(|(s, _)| right_side(s)) {
            let callee = world.called(r);
            match turns
                .iter()
                .find(|(of, _)| of.iter().any(|t| std::ptr::eq(*t, r)))
            {
                Some((_, via)) => handed.extend(callee.map(|of| Handed {
                    of,
                    role: Some(Role::Loop(b.name.to_string())),
                    via: via.clone(),
                })),
                None => out.extend(callee),
            }
            for (k, t) in passed(r) {
                let mut of = Vec::new();
                functions(world, t, &mut of);
                match flow.does(world, r, k) {
                    Does::Translates(via) => {
                        let role = callee.and_then(|f| {
                            let to = world.body_at(f)?;
                            let p = &to.names[fns(to).nth(k)?.index()].source;
                            let f = speech(b.file.as_ref())(b, &named(f));
                            Some(Role::As(format!("`{p}` of `{f}`")))
                        });
                        handed.extend(of.into_iter().map(|of| Handed {
                            of,
                            role: role.clone(),
                            via: via.clone(),
                        }));
                    }
                    Does::Calls => out.extend(of),
                    Does::Neither => {}
                }
            }
        }
    }

    // What runs on another machine, by whose translator.
    let mut away: QuickMap<FnId, Vec<Translator>> = QuickMap::default();
    let mut open: Vec<(FnId, Translator)> = (handed.iter())
        .flat_map(|h| h.via.iter().map(|v| (h.of, v.clone())))
        .collect();
    while let Some((id, via)) = open.pop() {
        let known = away.entry(id).or_default();
        if known.contains(&via) {
            continue;
        }
        known.push(via.clone());
        open.extend(
            uses.get(&id)
                .into_iter()
                .flatten()
                .map(|f| (*f, via.clone())),
        );
    }
    // What runs on the CPU: what no translator gets, and all it uses.
    let mut here: QuickSet<FnId> = QuickSet::default();
    let mut open: Vec<FnId> = bodies
        .iter()
        .map(|b| b.0)
        .filter(|i| !away.contains_key(i))
        .collect();
    while let Some(id) = open.pop() {
        if here.insert(id) {
            open.extend(uses.get(&id).into_iter().flatten());
        }
    }

    /// What is known of one declaration, its instances together.
    #[derive(Default)]
    struct Said {
        /// Each machine, as the lens and as a sentence names it.
        machines: BTreeSet<(String, String)>,
        here: bool,
        roles: Vec<String>,
        callers: Vec<String>,
        needs: Vec<String>,
    }
    let source = |id: FnId| {
        let b = world.body_at(id)?;
        let s = crate::insight::held_by(program, world, b)?.0;
        Some((crate::insight::declared(program, s), b))
    };
    let mut said: BTreeMap<usize, Said> = BTreeMap::new();
    for (id, via) in &away {
        let Some((s, b)) = source(*id).filter(|(_, b)| !b.name.contains("@lambda")) else {
            continue;
        };
        let to = said.entry(s.index()).or_default();
        to.here |= here.contains(id);
        for (with, given) in via {
            let words = machine(program, with);
            to.machines.insert(match words {
                Some(name) => (name.clone(), format!("the {name}")),
                None => {
                    let with = speech(b.file.as_ref())(b, with);
                    (with.to_string(), format!("the target of `{with}`"))
                }
            });
            for part in given.iter().flat_map(parts) {
                let text = b.spellings.speech(b.file.as_deref()).ty(part).to_string();
                if !to.needs.contains(&text) && holds(&bodies, &uses, *id, part) {
                    to.needs.push(text);
                }
            }
        }
    }
    let mut add = |id: FnId, text: String, role: bool| {
        let Some(to) = source(id).and_then(|(s, _)| said.get_mut(&s.index())) else {
            return;
        };
        let list = if role { &mut to.roles } else { &mut to.callers };
        if !list.contains(&text) {
            list.push(text);
        }
    };
    for h in handed.iter() {
        match &h.role {
            Some(Role::As(role)) => add(h.of, role.clone(), true),
            Some(Role::Loop(of)) => {
                let of = of.split(['<', '@']).next().unwrap_or(of);
                add(
                    h.of,
                    format!("a loop of `{}`", program.spellings.written(of)),
                    false,
                );
            }
            None => {}
        }
    }
    for (id, _) in &bodies {
        let Some((s, b)) = source(*id) else { continue };
        for f in uses.get(id).into_iter().flatten() {
            if source(*f).is_some_and(|(of, _)| of != s) {
                let by = speech(b.file.as_ref())(b, &program.functions[s.index()].name);
                let lambda = if b.name.contains("@lambda") {
                    "a lambda of "
                } else {
                    ""
                };
                add(*f, format!("{lambda}`{by}`"), false);
            }
        }
    }
    (said.into_iter())
        .map(|(s, n)| {
            let f = &program.functions[s];
            let mut on: Vec<(String, String)> = n.machines.into_iter().collect();
            if n.here {
                on.push(("CPU".to_string(), "the CPU".to_string()));
            }
            let (short, long): (Vec<String>, Vec<String>) = on.into_iter().unzip();
            let mut why = Vec::new();
            if !n.roles.is_empty() {
                why.push(format!("as {}", list(&n.roles)));
            }
            if !n.callers.is_empty() {
                why.push(format!("called by {}", list(&n.callers)));
            }
            let mut text = format!("Runs on {}", long.join(" and "));
            if !why.is_empty() {
                text += &format!(": {}", why.join(", "));
            }
            text.push('.');
            if !n.needs.is_empty() {
                let needs: Vec<String> = n.needs.iter().map(|t| format!("`{t}`")).collect();
                text += &format!(" Needs {}.", needs.join(", "));
            }
            FnNote {
                name: program.spellings.speech(f.module.as_deref()).name(&f.name),
                file: f.module.as_ref().map(|m| m.to_string()),
                line: f.line,
                title: short.join(", "),
                why: text,
            }
        })
        .collect()
}

/// Whether `id` or what it uses computes with a value of `part`.
fn holds(
    bodies: &[(FnId, &Body)],
    uses: &QuickMap<FnId, Vec<FnId>>,
    id: FnId,
    part: &Type,
) -> bool {
    let (mut seen, mut open) = (QuickSet::default(), vec![id]);
    while let Some(id) = open.pop() {
        if !seen.insert(id) {
            continue;
        }
        let body = bodies.iter().find(|b| b.0 == id).map(|b| b.1);
        if body.is_some_and(|b| b.names.iter().any(|n| within(&n.ty, part))) {
            return true;
        }
        open.extend(uses.get(&id).into_iter().flatten());
    }
    false
}

/// Whether `t` is `part` or an array of it.
fn within(t: &Type, part: &Type) -> bool {
    t == part || t.elem().is_some_and(|e| within(e, part))
}
