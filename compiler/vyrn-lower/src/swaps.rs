//! The theorems a build may replace code by: an equality of two calls that run.
//!
//! [`state`] writes each side of such a theorem as a function over the theorem's
//! parameters, so the checker types it, the lowering makes its instances and the
//! ownership kernel judges it as any other. [`crate::join`] then looks for the rows of
//! one side in a decided body and puts the other in their place.

use std::collections::{HashMap, HashSet};

use vyrn_frontend::ast::{
    BinOp, Bounded, Bounds, Expr, FnId, Function, Id, Kind, Program, ProtocolDecl, SourceBody,
    Stmt, Swap, Theorem, Type,
};
use vyrn_frontend::checker::{check_appended, Recorded};
use vyrn_frontend::diagnostics::Diagnostic;
use vyrn_frontend::prelude::{grants, Role};
use vyrn_frontend::proved::unmet;
use vyrn_frontend::types::{solve_param, substitute, Bound};

/// The most ways the calls of one side are looked for in one body.
const WAYS: usize = 64;

/// The two sides of the claim of `t`, if both may run: an equality with no premise, over
/// values that exist outside proofs.
fn sides<'t>(
    program: &Program,
    fns: &HashMap<&str, (FnId, &Function)>,
    t: &'t Theorem,
) -> Option<[&'t Expr; 2]> {
    let Expr::Binary {
        op: BinOp::Eq,
        lhs,
        rhs,
        ..
    } = &t.claim
    else {
        return None;
    };
    let runs = |e: &Expr| {
        let mut ok = true;
        vyrn_frontend::ast::each_expr_in(e, &mut |e| {
            if let Expr::Call { name, .. } = e {
                let of = fns.get(name.as_str());
                ok &= of.is_none_or(|(_, f)| !program.is_logic(f));
            }
            ok
        });
        ok
    };
    let of_values = t
        .params
        .iter()
        .all(|p| p.clause.is_none() && p.ty != Type::PROP && program.logic_type(&p.ty).is_none());
    let plain = !t.is_intrinsic
        && t.of.is_none()
        && t.type_params.iter().all(|p| p.kind == Kind::Type)
        && [lhs, rhs].iter().any(|e| matches!(***e, Expr::Call { .. }));
    (plain && of_values && runs(lhs) && runs(rhs)).then_some([lhs, rhs])
}

/// The body that answers the side `e`. A parameter is the caller's, so a copy answers it.
fn answer(e: &Expr, line: usize) -> Vec<Stmt> {
    let value = match e {
        Expr::Var { .. } => Expr::call(crate::core::COPY, vec![e.clone()], line),
        _ => e.clone(),
    };
    vec![Stmt::ret(value, line)]
}

/// Leaves out of `program` and `record` what [`state`] added, and states again the
/// theorems none of whose lines `refused` names, now or in an earlier call, which `not`
/// holds. `false` where it names none.
pub(crate) fn restate(
    program: &mut Program,
    record: &mut Recorded,
    refused: &[Diagnostic],
    not: &mut Vec<Swap>,
) -> bool {
    let named = |s: &Swap| {
        let here = |d: &Diagnostic| d.line == s.line && d.file.as_deref() == s.module.as_deref();
        refused.iter().any(here)
    };
    let out: Vec<Swap> = program.swaps.iter().filter(|s| named(s)).cloned().collect();
    let Some(first) = program.swaps.first().filter(|_| !out.is_empty()) else {
        return false;
    };
    let from = first.sides[0].index();
    let before = |b: &SourceBody| !matches!(b, SourceBody::Fn(i) if *i as usize >= from);
    record.reads.retain(|(b, _)| before(b));
    record.entries.retain(|(b, _)| before(b));
    program.functions.truncate(from);
    program.swaps.clear();
    not.extend(out);
    state(program, record, not);
    true
}

/// Adds the sides of each theorem of `program` a build may use to its functions, and
/// their types to `record`, but of those of `not`. A theorem the checker cannot type
/// outside the logic is left out.
pub(crate) fn state(program: &mut Program, record: &mut Recorded, not: &[Swap]) {
    if program.theorems.is_empty() && program.lemmas.is_empty() {
        return;
    }
    let fns = crate::by_name(program);
    let of = |t: &Theorem| Some((t.clone(), sides(program, &fns, t)?.map(Expr::clone)));
    let stated: Vec<(Theorem, [Expr; 2])> = (program.theorems.iter().chain(&program.lemmas))
        .filter(|t| {
            !not.iter()
                .any(|s| s.theorem == t.name && s.module == t.module)
        })
        .filter_map(of)
        .collect();
    let mut names = HashSet::new();
    let stated: Vec<_> = (stated.into_iter())
        .filter(|(t, _)| names.insert(t.name.clone()))
        .collect();
    let function = |t: &Theorem, end: &str, ret: Type, body: Vec<Stmt>| Function {
        module: t.module.clone(),
        type_params: t.type_params.clone(),
        type_bounds: t.type_bounds.clone(),
        ..Function::synth(format!("{}{end}", t.name), t.params.clone(), ret, body)
    };
    // The type of a side is what the checker finds for it alone.
    let probes: Vec<Vec<Function>> = (stated.iter())
        .map(|(t, es)| {
            let probe = |(i, e): (usize, &Expr)| Stmt::Let {
                name: format!("@{i}"),
                mutable: false,
                ty: None,
                clause: None,
                value: e.clone(),
                line: t.line,
                col: 0,
                id: Id::NEW,
            };
            let stmts = es.iter().enumerate().map(probe).collect();
            vec![function(t, "@sides", Type::Unit, stmts)]
        })
        .collect();
    let mut found: Vec<(usize, Type)> = Vec::new();
    let from = program.functions.len();
    typed(program, 0, probes, &mut |program, i, at, r| {
        let Some(body) = program.functions[at].body.written() else {
            return;
        };
        let [Stmt::Let { value: a, .. }, Stmt::Let { value: b, .. }] = &body.stmts[..] else {
            return;
        };
        let of = |e: &Expr| r.node_types.get(&e.id()).cloned();
        found.extend(
            of(a)
                .filter(|ty| Some(ty) == of(b).as_ref())
                .map(|ty| (i, ty)),
        );
    });
    program.functions.truncate(from);
    let fns = (found.iter())
        .map(|(i, ty)| {
            let (t, es) = &stated[*i];
            let [left, right] = es.each_ref().map(|e| answer(e, t.line));
            vec![
                function(t, Swap::ENDS[0], ty.clone(), left),
                function(t, Swap::ENDS[1], ty.clone(), right),
            ]
        })
        .collect();
    let mut swaps = Vec::new();
    let tails = typed(program, 0, fns, &mut |_, i, at, _| {
        let (t, _) = &stated[found[i].0];
        swaps.push(Swap {
            theorem: t.name.clone(),
            module: t.module.clone(),
            line: t.line,
            sides: [FnId::nth(at), FnId::nth(at + 1)],
            proved: false,
        });
    });
    tails.into_iter().for_each(|tail| record.extend(tail));
    program.swaps = swaps;
}

/// Appends the functions of each group to `program`, types them and calls `on` with each
/// group's place, `first` and up, where its functions start, and the types. The groups are
/// typed together; where the checker refuses one, each half is typed alone, down to the
/// group it refuses, which is left out.
fn typed(
    program: &mut Program,
    first: usize,
    mut groups: Vec<Vec<Function>>,
    on: &mut dyn FnMut(&Program, usize, usize, &Recorded),
) -> Vec<Recorded> {
    if groups.is_empty() {
        return Vec::new();
    }
    let at = program.functions.len();
    program.functions.extend(groups.iter().flatten().cloned());
    program.number_appended(at);
    let ((diags, derives, _), tail) = check_appended(program, at, None);
    if diags.is_empty() && derives.is_empty() {
        let mut start = at;
        for (i, g) in groups.iter().enumerate() {
            on(program, first + i, start, &tail);
            start += g.len();
        }
        return vec![tail];
    }
    program.functions.truncate(at);
    if groups.len() == 1 {
        return Vec::new();
    }
    let half = groups.len() / 2;
    let rest = groups.split_off(half);
    let mut tails = typed(program, first, groups, on);
    tails.extend(typed(program, first + half, rest, on));
    tails
}

type Calls = Vec<(String, HashMap<String, Bound>)>;

/// The calls each side of a theorem makes, which a body with that side makes too: what
/// says which instances of a generic theorem a program needs.
pub(crate) struct Patterns<'p> {
    program: &'p Program,
    /// Each side by the first call it makes.
    by_call: HashMap<String, Vec<Side>>,
}

/// One side of a generic theorem.
struct Side {
    /// The theorem, by its place in [`Program::swaps`].
    swap: usize,
    /// A declaration whose clause asks for the laws the proof rests on.
    laws: Function,
    calls: Calls,
}

/// What the type arguments of the side `f`, which makes `calls`, have to prove for the
/// theorem to hold of them, as the bounds of a clause. The proof takes a protocol's
/// theorems for granted, and takes the `==` of an `Eq` type for equality. `None` for a
/// bound no call shows a type to meet.
fn asked(program: &Program, f: &Function, calls: &Calls) -> Option<Function> {
    let declared = &program.protocols;
    let all = || {
        declared
            .iter()
            .chain(vyrn_frontend::prelude::protocols(declared))
    };
    let lawful_eq = || {
        let word = vyrn_logic::LAWFUL_EQ.rsplit('.').next().unwrap_or_default();
        let of =
            |p: &&ProtocolDecl| p.module.is_some() && program.spellings.written(&p.name) == word;
        declared
            .iter()
            .find(of)
            .map_or(word.to_string(), |p| p.name.to_string())
    };
    let mut laws = Bounds::default();
    for (tp, bs) in f.type_bounds.iter() {
        let mut of = Vec::new();
        for b in bs {
            if !b.fixes.is_empty() {
                return None;
            }
            let before = of.len();
            for p in all().filter(|p| grants(declared, &b.protocol, &p.name)) {
                if !p.theorems.is_empty() {
                    of.push(Bounded::plain(p.name.to_string()));
                } else if p.name == Role::Eq.name() {
                    of.push(Bounded::plain(lawful_eq()));
                }
            }
            // A call whose own bound asks as much was checked where it stands.
            let param = Bound::Type(Type::Param(tp.as_str().into()));
            let met = |(name, given): &(String, HashMap<String, Bound>)| {
                let of = program.functions.iter().find(|g| g.name == *name);
                of.is_some_and(|g| {
                    (g.type_bounds.iter()).any(|(q, bs)| {
                        given.get(q) == Some(&param)
                            && bs
                                .iter()
                                .any(|h| grants(declared, &h.protocol, &b.protocol))
                    })
                })
            };
            if of.len() == before && !calls.iter().any(met) {
                return None;
            }
        }
        laws.insert(tp.clone(), of);
    }
    Some(Function {
        clause_bounds: laws,
        ..Function::synth("@laws", Vec::new(), Type::Unit, Vec::new())
    })
}

impl<'p> Patterns<'p> {
    pub(crate) fn of(program: &'p Program, calls: impl Fn(&'p Function) -> Calls) -> Self {
        let mut by_call: HashMap<String, Vec<Side>> = HashMap::new();
        for (i, s) in program.swaps.iter().enumerate() {
            for side in s.sides {
                let f = &program.functions[side.index()];
                if f.type_params.is_empty() {
                    continue;
                }
                let made = calls(f);
                let Some((first, _)) = made.first() else {
                    continue;
                };
                if let Some(laws) = asked(program, f, &made) {
                    let of = Side {
                        swap: i,
                        laws,
                        calls: made.clone(),
                    };
                    by_call.entry(first.clone()).or_default().push(of);
                }
            }
        }
        Patterns { program, by_call }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.by_call.is_empty()
    }

    /// Whether `f` is a side of a theorem.
    pub(crate) fn states(&self, f: FnId) -> bool {
        self.program.swaps.iter().any(|s| s.sides.contains(&f))
    }

    /// Both sides of each theorem one side of which a body that makes `calls` may hold,
    /// at the type arguments its calls give them.
    pub(crate) fn met(&self, calls: &Calls) -> Calls {
        let mut out: Calls = Vec::new();
        let mut once: Vec<&(String, HashMap<String, Bound>)> = Vec::new();
        for c in calls {
            if !once.contains(&c) {
                once.push(c);
            }
        }
        let mut names = HashSet::new();
        for name in once.iter().map(|c| &c.0).filter(|n| names.insert(*n)) {
            for of in self.by_call.get(name).into_iter().flatten() {
                let sides = self.program.swaps[of.swap].sides;
                let params = &self.program.functions[sides[0].index()].type_params;
                let mut ways = vec![HashMap::new()];
                for want in &of.calls {
                    ways = (ways.iter())
                        .flat_map(|w| once.iter().filter_map(|have| fits(want, have, w)))
                        .take(WAYS)
                        .collect();
                }
                for w in ways {
                    let known = params.iter().all(|p| w.contains_key(&p.name));
                    if !known || unmet(self.program, &of.laws, &|p| w.get(p)).is_some() {
                        continue;
                    }
                    let from = out.len();
                    for s in sides {
                        let call = (
                            self.program.functions[s.index()].name.to_string(),
                            w.clone(),
                        );
                        if !out[from..].contains(&call) {
                            out.push(call);
                        }
                    }
                }
            }
        }
        out
    }
}

/// `so_far` with what makes the call `want` of a theorem the call `have` of a body.
fn fits(
    want: &(String, HashMap<String, Bound>),
    have: &(String, HashMap<String, Bound>),
    so_far: &HashMap<String, Bound>,
) -> Option<HashMap<String, Bound>> {
    if want.0 != have.0 {
        return None;
    }
    let mut out = so_far.clone();
    let mut keys: Vec<&String> = want.1.keys().collect();
    keys.sort_unstable();
    for k in keys {
        match (&want.1[k], have.1.get(k)?) {
            (Bound::Type(w), Bound::Type(h)) => {
                solve_param(w, h, &mut out);
                if substitute(w, &out) != *h {
                    return None;
                }
            }
            (w, h) if w == h => {}
            _ => return None,
        }
    }
    Some(out)
}

/// The theorem `s` came from.
pub(crate) fn theorem<'p>(program: &'p Program, s: &Swap) -> Option<&'p Theorem> {
    let of = |t: &&Theorem| t.name == s.theorem && t.module == s.module;
    (program.theorems.iter().chain(&program.lemmas)).find(of)
}

/// Proves the theorems of imported modules that a body of `program` may have a use for,
/// and tells `world` which of them hold. The check proved the root's.
pub(crate) fn prove(program: &mut Program, world: &crate::World) {
    if program.swaps.is_empty() {
        return;
    }
    let asked: Vec<(usize, Theorem)> = (program.swaps.iter().enumerate())
        .filter(|(_, s)| s.module.is_some() && s.sides.iter().all(|f| world.has_body(*f)))
        .filter_map(|(i, s)| Some((i, theorem(program, s)?.clone())))
        .collect();
    let held = match asked.is_empty() {
        true => Vec::new(),
        false => crate::theorem::proves(
            program,
            &world.ownership.record,
            &asked.iter().map(|(_, t)| t).collect::<Vec<_>>(),
        ),
    };
    for ((i, _), held) in asked.iter().zip(held) {
        program.swaps[*i].proved = held;
    }
    for s in program.swaps.iter_mut().filter(|s| s.module.is_none()) {
        s.proved = true;
    }
    let shown = (program.swaps.iter().enumerate())
        .filter(|(_, s)| s.proved)
        .map(|(i, _)| i);
    _ = world.shown.set(shown.collect());
}
