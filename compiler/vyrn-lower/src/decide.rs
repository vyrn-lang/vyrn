//! What a condition is where constants alone decide it, as `rank(lowest) <= 1` is for the
//! build setting `lowest`.
//!
//! It reads the core, where the checker's answers are rows: the callee of each call, the
//! impl an operator calls, and each check a crossing makes. A row it does not know decides
//! nothing. No arithmetic is folded, because a sum wraps at the width of its type.

use std::sync::Arc;
use vyrn_frontend::hash::{QuickMap, QuickSet};

use vyrn_frontend::ast::{BinOp, Capability, FnId, Function, NodeId, Program, Type, UnOp};
use vyrn_frontend::core::{
    rows, Arg, Arm, Body, Callee, Ctor, Lit, Name, Op, Place, Rhs, St, Target, Test, Val,
};
use vyrn_frontend::diagnostics::Diagnostic;
use vyrn_frontend::prelude::{intrinsic_op, Spec};
use vyrn_frontend::types::{resolved, Decls};

use crate::World;

/// How many calls deep a constant is looked for.
const DEPTH: u8 = 8;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Const {
    Int(i64),
    Bool(bool),
    Text(String),
    /// A member with no fields of a union, by its name.
    Member(String),
    /// A function the program declares.
    Fn(String),
}

/// The names of a frame that hold a constant at the row a walk is at.
#[derive(Debug, Clone, Default)]
pub(crate) struct Known {
    here: QuickMap<Name, Const>,
    /// The parameters that hold one in the whole frame, since no row gives them another. They
    /// stand apart, so a walk that knows nothing else has nothing to forget.
    always: Arc<QuickMap<Name, Const>>,
}

/// Whether the constant `c` is a value of `ty` as it stands: a crossing into `ty` checks
/// nothing and changes nothing.
fn fits(c: &Const, ty: &Type, decls: &dyn Decls) -> bool {
    match c {
        Const::Bool(_) => *ty == Type::Bool,
        // A literal past `Int64`'s range is stored as a negative number.
        Const::Int(n) => match ty {
            Type::Int => true,
            Type::IntN { signed, .. } => *signed || *n >= 0,
            _ => false,
        },
        // A crossing into a type with a rule is a call of its own.
        Const::Text(_) => resolved(ty, decls).is_string(),
        Const::Member(m) => tag(ty, m, decls).is_some(),
        Const::Fn(_) => matches!(ty, Type::Fn(..)),
    }
}

/// The tag of the member `m` in `ty`, a union with no rule whose member `m` has no fields.
fn tag(ty: &Type, m: &str, decls: &dyn Decls) -> Option<u64> {
    let ruled = |t: &Type| {
        let d = vyrn_frontend::types::decl_name(t).and_then(|n| decls.decl(n));
        d.is_some_and(|d| d.predicate.is_some())
    };
    let Type::Enum(vs) = &*resolved(ty, decls) else {
        return None;
    };
    let at = vs.iter().position(|v| v.name == m)?;
    let plain = !ruled(ty) && !ruled(&Type::Named(m.into())) && vs[at].payload.is_empty();
    plain.then_some(at as u64)
}

/// Calls `f` with each name the row `s`, or a row under it, may give another value.
pub(crate) fn assigned(s: &St, f: &mut impl FnMut(Name)) {
    for (s, _) in s.rows() {
        let rhs = match s {
            St::Let(n, rhs) => {
                f(*n);
                rhs
            }
            St::Do { rhs, .. } => rhs,
            St::Store { place, .. } => {
                if let Some(n) = Arg::Place(place.clone()).root() {
                    f(n);
                }
                continue;
            }
            St::Switch { arms, .. } => {
                arms.iter().flat_map(|a| &a.binds).for_each(|n| f(*n));
                continue;
            }
            _ => continue,
        };
        if let Rhs::Call { args, .. } = rhs {
            let written = args.iter().filter(|(_, c)| *c != Capability::Read);
            written.filter_map(|(a, _)| a.root()).for_each(&mut *f);
        }
    }
}

/// The constant that the literal `v` is.
pub(crate) fn constant(v: &Val) -> Option<Const> {
    match v {
        Val::Lit(Lit::Int(n)) => Some(Const::Int(*n)),
        Val::Lit(Lit::Bool(b)) => Some(Const::Bool(*b)),
        Val::Lit(Lit::Str(s)) => Some(Const::Text(s.clone())),
        _ => None,
    }
}

impl Known {
    fn forget(&mut self, s: &St) {
        if !self.here.is_empty() {
            assigned(s, &mut |n| _ = self.here.remove(&n));
        }
    }

    fn of(&self, n: Name) -> Option<&Const> {
        self.here.get(&n).or_else(|| self.always.get(&n))
    }

    /// The constant `v` is.
    pub(crate) fn val(&self, v: &Val) -> Option<Const> {
        match v {
            Val::Name(n) => self.of(*n).cloned(),
            // A text is compared where it stands ([`compared`]), and not copied for it.
            Val::Lit(Lit::Str(_)) => None,
            Val::Lit(_) => constant(v),
        }
    }

    /// The text that `v` is.
    fn text<'a>(&'a self, v: &'a Val) -> Option<&'a str> {
        match v {
            Val::Lit(Lit::Str(s)) => Some(s),
            Val::Name(n) => match self.of(*n)? {
                Const::Text(s) => Some(s),
                _ => None,
            },
            _ => None,
        }
    }

    /// Takes each of `params` as known in all of `body`, where its constant fits its type and
    /// no row gives it another value.
    pub(crate) fn start(world: &World, body: &Body, params: &[(Name, Const)]) -> Known {
        let decls = world.ownership.proto.types();
        let mut always: QuickMap<Name, Const> = (params.iter())
            .filter(|(n, c)| fits(c, &body.names[n.index()].ty, decls))
            .cloned()
            .collect();
        for s in &body.stmts {
            assigned(s, &mut |n| _ = always.remove(&n));
        }
        Known {
            here: QuickMap::default(),
            always: always.into(),
        }
    }

    /// Whether the condition `v` holds.
    pub(crate) fn holds(&self, v: &Val) -> Option<bool> {
        match self.val(v)? {
            Const::Bool(b) => Some(b),
            _ => None,
        }
    }
}

/// How a walked list of rows ended.
enum End {
    Falls,
    Returns(Const),
}

/// What reads the constants of a program.
pub(crate) struct Decide<'w> {
    pub world: &'w World,
    /// The constants of module state.
    pub state: &'w QuickMap<String, Const>,
    /// What answers whether a translator takes a function, where a claim asks.
    pub ask: Option<Ask<'w>>,
}

/// Whether the translator named last, given the type in the middle, takes the function named first.
pub type Ask<'w> = &'w dyn Fn(&str, Option<&Type>, &str) -> bool;

impl Decide<'_> {
    fn decls(&self) -> &QuickMap<String, vyrn_frontend::ast::TypeDecl> {
        self.world.ownership.proto.types()
    }

    /// Reads the row `s` of `body` into `known`, but an `if`'s and a loop's own rows, whose
    /// names it forgets.
    pub(crate) fn row(&self, body: &Body, s: &St, known: &mut Known) {
        self.step(body, s, known, 0);
    }

    fn step(&self, body: &Body, s: &St, known: &mut Known, depth: u8) {
        let (n, c) = match s {
            St::Let(n, rhs) => (*n, self.rhs(body, rhs, known, depth)),
            St::Store {
                place: Place::Name(n),
                value,
                ..
            } => (*n, known.val(value)),
            _ => return known.forget(s),
        };
        known.forget(s);
        if let Some(c) = c.filter(|c| fits(c, &body.names[n.index()].ty, self.decls())) {
            known.here.insert(n, c);
        }
    }

    fn rhs(&self, body: &Body, rhs: &Rhs, known: &Known, depth: u8) -> Option<Const> {
        let signed = |v: &Val| match v {
            Val::Name(n) => match body.names[n.index()].ty {
                Type::Int => Some(true),
                Type::IntN { signed, .. } => Some(signed),
                _ => None,
            },
            Val::Lit(_) => None,
        };
        match rhs {
            Rhs::Val(v) => known.val(v),
            Rhs::Read(Place::Name(n)) => known.val(&Val::Name(*n)),
            Rhs::Read(Place::Global(g)) => self.state.get(g).cloned(),
            Rhs::Prim(Op::Un(UnOp::Not), vs, _) => Some(Const::Bool(!known.holds(vs.first()?)?)),
            Rhs::Prim(Op::Un(UnOp::Neg), vs, _) => match vs.as_slice() {
                [Val::Lit(Lit::Int(n))] if *n >= 0 => Some(Const::Int(-n)),
                _ => None,
            },
            Rhs::Prim(Op::Bin(op), vs, _) => compared(*op, vs, known, signed),
            Rhs::Call {
                callee,
                args,
                kind: Callee::Ctor,
                ..
            } if args.is_empty() => Some(Const::Member(callee.clone())),
            Rhs::Make(Ctor::Closure(Target::Fn(f)), held) if held.is_empty() => {
                self.ask.map(|_| Const::Fn(f.clone()))
            }
            Rhs::Call {
                callee,
                args,
                solved,
                targets,
                ..
            } if (intrinsic_op(callee)).is_some_and(|o| matches!(o.spec, Spec::Translates)) => {
                let ([(Arg::Val(f), _)], [Target::Fn(with)]) = (&args[..], &targets[..]) else {
                    return None;
                };
                let Const::Fn(f) = known.val(f)? else {
                    return None;
                };
                let given = crate::sends::given(solved);
                self.ask.map(|ask| Const::Bool(ask(&f, given, with)))
            }
            Rhs::Call {
                args,
                write_back: false,
                kind: Callee::Fn(id),
                ret: Some(ret),
                targets,
                awaits: None,
                ..
            } if targets.is_empty() => {
                let args: Option<Vec<Const>> = (args.iter())
                    .map(|(a, c)| match a {
                        _ if *c != Capability::Read => None,
                        Arg::Val(v) => known.val(v),
                        Arg::Place(p) => self.rhs(body, &Rhs::Read(p.clone()), known, depth),
                    })
                    .collect();
                let id = match self.ask {
                    Some(_) => self.world.called(rhs).unwrap_or(*id),
                    None => *id,
                };
                let c = self.call(id, args?, depth)?;
                fits(&c, ret, self.decls()).then_some(c)
            }
            _ => None,
        }
    }

    /// What the function `id` returns for `args`, where running it does nothing else.
    fn call(&self, id: FnId, args: Vec<Const>, depth: u8) -> Option<Const> {
        let body = &self.world.bodies.get(&id)?.as_ref()?.body;
        if depth == DEPTH || body.params.len() != args.len() {
            return None;
        }
        let mut known = Known::default();
        for (n, c) in body.params.iter().zip(args) {
            if !fits(&c, &body.names[n.index()].ty, self.decls()) {
                return None;
            }
            known.here.insert(*n, c);
        }
        match self.run(body, &body.stmts, &mut known, depth + 1)? {
            End::Returns(c) => Some(c),
            End::Falls => None,
        }
    }

    /// Runs `ss`, or `None` at the first row that is no constant's.
    fn run(&self, body: &Body, ss: &[St], known: &mut Known, depth: u8) -> Option<End> {
        for s in ss {
            let inner = match s {
                St::Let(n, _)
                | St::Store {
                    place: Place::Name(n),
                    ..
                } => {
                    self.step(body, s, known, depth);
                    known.of(*n)?;
                    continue;
                }
                St::Return { value, .. } => return known.val(value.as_ref()?).map(End::Returns),
                St::If {
                    cond, then, els, ..
                } => match known.holds(cond)? {
                    true => then,
                    false => els,
                },
                St::Block { body, .. } => body,
                // A function of the program holds nothing to release.
                St::Drop(n, ..) if matches!(known.of(*n), Some(Const::Fn(_))) => continue,
                St::Switch { on, arms, .. } => &self.arm(body, on, arms, known)?.body,
                _ => return None,
            };
            if let End::Returns(c) = self.run(body, inner, known, depth)? {
                return Some(End::Returns(c));
            }
        }
        Some(End::Falls)
    }

    /// The arm that a switch on the constant `on` takes.
    fn arm<'a>(&self, body: &Body, on: &Val, arms: &'a [Arm], known: &Known) -> Option<&'a Arm> {
        let (Val::Name(n), Const::Member(m)) = (on, known.val(on)?) else {
            return None;
        };
        let tag = tag(&body.names[n.index()].ty, &m, self.decls())?;
        for a in arms {
            match a.test {
                Test::Tag(t) if t != tag => {}
                Test::Tag(_) | Test::Else => return a.binds.is_empty().then_some(a),
                Test::Holds(_) => return None,
            }
        }
        None
    }
}

/// The comparison `op` of two integers, or whether two texts are equal. A negative number
/// beside no name of a signed type may be one past `Int64`'s range.
fn compared(
    op: BinOp,
    vs: &[Val],
    known: &Known,
    signed: impl Fn(&Val) -> Option<bool>,
) -> Option<Const> {
    let holds = op.row().cmp?;
    let [l, r] = vs else { return None };
    if matches!(op, BinOp::Eq | BinOp::NotEq) {
        if let (Some(a), Some(b)) = (known.text(l), known.text(r)) {
            return Some(Const::Bool((a == b) == (op == BinOp::Eq)));
        }
    }
    let (Const::Int(a), Const::Int(b)) = (known.val(l)?, known.val(r)?) else {
        return None;
    };
    let ordered = (a >= 0 && b >= 0) || signed(l).or(signed(r)) == Some(true);
    ordered.then(|| Const::Bool(holds.holds(Some(a.cmp(&b)))))
}

/// What each `where` clause of `program` that is about its own function answers
/// ([`vyrn_frontend::ast::claim_name`]), with `ask` to answer for a translator: `None` where no
/// constant decides it. Each is decided when the iterator reaches it.
pub fn claims<'p>(
    program: &'p Program,
    world: &'p World,
    ask: Ask<'p>,
) -> impl Iterator<Item = (&'p Function, Option<bool>)> {
    let decide = Decide {
        world,
        state: &world.constants,
        ask: Some(ask),
    };
    (program.functions.iter())
        .filter(|f| vyrn_frontend::ast::claimed(&f.name).is_some())
        .map(move |f| {
            let id = world.fn_id(&f.name);
            let holds = match id.and_then(|id| decide.call(id, Vec::new(), 0)) {
                Some(Const::Bool(b)) => Some(b),
                _ => None,
            };
            (f, holds)
        })
}

/// Each call outside the `where` clause of a function that asks whether a translator takes a
/// function, refused at its line. A function that asks about its own parameter only hands the
/// question on, so its caller is judged.
pub fn asked_outside(program: &Program, world: &World) -> Vec<Diagnostic> {
    let asks = |o: &Function| {
        matches!(
            intrinsic_op(&o.name).map(|o| &o.spec),
            Some(Spec::Translates)
        )
    };
    if !program.intrinsics().iter().any(asks) {
        return Vec::new();
    }
    let bodies = || {
        let ids = (0..world.fn_rows().len()).map(FnId::nth);
        // As the check left them: [`World::body_at`] would prove the checks of each.
        ids.filter_map(|id| Some((id, &world.bodies.get(&id)?.as_ref()?.body)))
    };
    let mut askers: QuickSet<FnId> = QuickSet::default();
    let asks = |askers: &QuickSet<FnId>, r: &Rhs| match r {
        Rhs::Call { callee, .. } => match intrinsic_op(callee) {
            Some(o) => matches!(o.spec, Spec::Translates),
            None => (world.called(r)).is_some_and(|f| askers.contains(&f)),
        },
        _ => false,
    };
    fn row<'b>(s: &'b St, b: &Body) -> Option<(&'b Rhs, usize)> {
        match s {
            St::Let(n, rhs) => Some((rhs, b.names[n.index()].line)),
            St::Do { rhs, line, .. } => Some((rhs, *line)),
            _ => None,
        }
    }
    let passes = |r: &Rhs, of: &dyn Fn(Name) -> bool| match r {
        Rhs::Call { args, .. } => (args.iter()).any(
            |(a, _)| matches!(a, Arg::Val(Val::Name(n)) | Arg::Place(Place::Name(n)) if of(*n)),
        ),
        _ => false,
    };
    // A program of which no function asks is walked once.
    let mut asked = false;
    loop {
        let before = askers.len();
        for (id, b) in bodies() {
            let own = |n: Name| b.params.contains(&n);
            if (rows(&b.stmts).filter_map(|(s, _)| row(s, b))).any(|(r, _)| {
                let here = asks(&askers, r);
                asked |= here;
                here && passes(r, &own)
            }) {
                askers.insert(id);
            }
        }
        if !asked {
            return Vec::new();
        }
        if askers.len() == before {
            break;
        }
    }
    let mut out = Vec::new();
    for (id, b) in bodies().filter(|(_, b)| vyrn_frontend::ast::claimed(&b.name).is_none()) {
        let made = |n: Name| {
            (rows(&b.stmts))
                .any(|(s, _)| matches!(s, St::Let(m, Rhs::Make(Ctor::Closure(_), _)) if *m == n))
        };
        for (r, line) in rows(&b.stmts).filter_map(|(s, _)| row(s, b)) {
            let Rhs::Call { callee, .. } = r else {
                continue;
            };
            if asks(&askers, r) && (!askers.contains(&id) || passes(r, &made)) {
                let callee = b.speech().name(callee);
                let rule = vyrn_frontend::rule!(ClaimOutside, callee);
                out.push(Diagnostic::refusal(line, 0, "check", rule).in_file(b.file.as_deref()));
            }
        }
    }
    out
}

/// The constants `init`, the body that fills module state, stores into a `let` nothing
/// changes later.
pub(crate) fn module_state(
    program: &Program,
    world: &World,
    init: &Body,
) -> QuickMap<String, Const> {
    let mut state = QuickMap::default();
    fill(
        program,
        world,
        init,
        &init.stmts,
        &mut Known::default(),
        &mut state,
    );
    state
}

/// [`module_state`] over the rows `ss` of `init`.
fn fill(
    program: &Program,
    world: &World,
    init: &Body,
    ss: &[St],
    known: &mut Known,
    state: &mut QuickMap<String, Const>,
) {
    for s in ss {
        let taken = match s {
            St::If {
                cond, then, els, ..
            } => known.holds(cond).map(|b| if b { then } else { els }),
            St::Block { body, .. } => Some(body),
            _ => None,
        };
        if let Some(ss) = taken {
            fill(program, world, init, ss, known, state);
            continue;
        }
        let ask = None;
        Decide { world, state, ask }.row(init, s, known);
        let St::Store {
            place: Place::Global(g),
            value,
            ..
        } = s
        else {
            continue;
        };
        let fixed = (program.globals.iter()).any(|d| d.name == *g && !d.mutable);
        if let Some(c) = known.val(value).filter(|_| fixed) {
            state.insert(g.clone(), c);
        }
    }
}

/// Whether `s` is an `if` the program wrote. A `while`'s own exit has no site and stays,
/// since an emitter reads a loop by it.
pub(crate) fn written_if(s: &St) -> bool {
    matches!(s, St::If { site, .. } if *site != NodeId::NONE)
}

/// Whether a row of `ss` branches on what a constant could decide.
pub(crate) fn branches(ss: &[St]) -> bool {
    rows(ss).any(|(s, _)| written_if(s))
}
