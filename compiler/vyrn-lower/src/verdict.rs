//! Per-function verdicts over the decided core, for `vyrn why --cost`.
//!
//! [`table`] judges each function the root file declares twice. It is
//! trap-free when no row its calls can reach is an explicit trap or a check
//! row the elision kept ([`Cause`]). It is a kernel, a function a GPU could
//! run, when it passes every rule of [`Unfit`], and its [`Form`] says how a
//! GPU holds its integers. Both read the bodies an
//! emitter reads ([`World::body_at`]), so they run after the effect
//! judgment, whose walk sees no check row, and join none of its sets: the
//! bodies are their own graph, solved by [`crate::fixpoint`].
//!
//! The trap-free verdict does not cover what no row states: an allocation
//! that finds no memory, a call stack or a region nesting past its limit,
//! and a failure inside a builtin with an effect, which the effect set
//! names.
//!
//! [`erased`] judges each function a call row for its effect enters by the
//! kernel's rules with the parameters' capabilities in place of the types:
//! the emitter removes a call into one that passes ([`Erased`]).

use vyrn_frontend::hash::QuickMap;

use vyrn_frontend::ast::{FnId, Intrinsic, Program, Type, TypeDecl};
use vyrn_frontend::core::check::Invariant;
use vyrn_frontend::core::{rows, Body, BorrowKind, Callee, Rhs, St, Val};
use vyrn_frontend::effects::{atom, Effect, Effects};

use crate::World;

/// What a row does that a trap-free function may not, or the call that
/// reaches one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trap {
    /// A call whose atom is `trap` (`panic`, `assert`), by its name, or a
    /// row that ends the path in a trap.
    Explicit(Option<String>),
    /// A check row the elision kept, by what it guards
    /// ([`crate::insight::guarded`]).
    Kept(&'static str),
    /// A call through a function value: its callee is unknown.
    Value,
    /// A call into an `extern fn` host import, which traps where the host
    /// lacks it.
    Extern(String),
    /// A call that resolves to no body to judge: a method or projection the
    /// core leaves to dispatch, or a function it did not build.
    Unbuilt(String),
    /// A call into a function that is not trap-free.
    Callee(String),
    /// A call that leaves an argument of a trap-free function to a default
    /// that is not.
    Default(String),
    /// A `=~` over a pattern no DFA matches, whose backtracking search traps
    /// past its step budget.
    Backtracks,
}

/// Why a function is not trap-free: a [`Trap`] and its source line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cause {
    pub trap: Trap,
    pub line: usize,
}

/// The name [`Trap::Explicit`] holds for a `panic`.
const PANIC: &str = "panic";

impl Trap {
    /// Whether a lane can hold it: a failed check or a `panic` ends the lane, and
    /// the CPU runs the lanes again to report it.
    fn ends_a_lane(&self) -> bool {
        match self {
            Trap::Explicit(f) => f.as_deref().is_none_or(|f| f == PANIC),
            Trap::Kept(_) | Trap::Callee(_) | Trap::Default(_) => true,
            Trap::Value | Trap::Extern(_) | Trap::Unbuilt(_) | Trap::Backtracks => false,
        }
    }
}

impl Cause {
    /// The cause as a clause after "no, ": with its line when `at` holds
    /// and the row has one.
    pub fn text(&self, at: bool) -> String {
        let (what, then) = match &self.trap {
            Trap::Explicit(Some(f)) => (format!("it calls `{f}`"), ""),
            Trap::Explicit(None) => ("it traps".into(), ""),
            Trap::Kept(what) => (format!("it keeps {} {what} check", article(what)), ""),
            Trap::Value => ("it calls a function value".into(), ""),
            Trap::Extern(f) => (format!("it calls the extern `{f}`"), ""),
            Trap::Unbuilt(f) => (format!("it calls `{f}`"), ", which has no body to judge"),
            Trap::Callee(f) => (format!("it calls `{f}`"), ", which is not trap-free"),
            Trap::Default(f) => (
                format!("it leaves an argument of `{f}` to its default"),
                ", which is not trap-free",
            ),
            Trap::Backtracks => ("it matches a pattern that backtracks".into(), ""),
        };
        match at && self.line > 0 {
            true => format!("{what} at line {}{then}", self.line),
            false => format!("{what}{then}"),
        }
    }
}

fn article(word: &str) -> &'static str {
    match word.starts_with(['a', 'e', 'i', 'o', 'u']) {
        true => "an",
        false => "a",
    }
}

/// Why a function is not a kernel: the first rule it fails, in this order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unfit {
    /// It has an effect other than `trap`; `None` where the judgment has no
    /// row for it.
    Effects(Option<Effects>),
    /// It is an erased call that is not trap-free.
    Traps,
    /// It traps in a way no lane does ([`Trap::ends_a_lane`]).
    Trap(Cause),
    /// It is in a cycle of the call graph.
    Recursive,
    /// A parameter, local or result is not an integer, `Float32` or `Bool`,
    /// or a `read` array or record of them: who, its type as spelled, and the type's kind.
    Type(String, String, Scalar),
    /// A loop that is no counter loop ([`crate::elide::counter_loop`]) and
    /// states no measure, at its first line.
    Loop(usize),
    /// A call into a function that is not a kernel, by name and line.
    Callee(String, usize),
    /// A parameter a call may write or take: its name and capability.
    Param(String, &'static str),
    /// A call into a function whose call stays, by name and line.
    Stays(String, usize),
}

/// The kind of a type no kernel holds. WGSL has no 64-bit float.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scalar {
    Float64,
    Other,
}

/// How a GPU holds a kernel's integers, by the number plan: 32-bit integers
/// and `Bool` natively, 8- and 16-bit integers packed into `u32` words, and
/// 64-bit integers and `Float32` emulated with `u32` words, because WGSL has
/// no such integer and leaves `f32` rounding to the device. `Packed` and `Emulated` name
/// the first type, in the order [`table`] reads them, that needs the form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Form {
    Native,
    Packed(String),
    Emulated(String),
}

impl Form {
    /// The form, after "yes, ": `native`, `packed UInt8`, `emulated Int64`.
    pub fn text(&self) -> String {
        match self {
            Form::Native => "native".into(),
            Form::Packed(t) => format!("packed {t}"),
            Form::Emulated(t) => format!("emulated {t}"),
        }
    }

    /// The form that holds both: the later in the plan, `self` on a tie.
    fn join(self, other: &Form) -> Form {
        let rank = |f: &Form| match f {
            Form::Native => 0,
            Form::Packed(_) => 1,
            Form::Emulated(_) => 2,
        };
        match rank(other) > rank(&self) {
            true => other.clone(),
            false => self,
        }
    }
}

impl Unfit {
    /// The rule as a clause after "no, ": with its line when `at` holds and
    /// the row has one.
    pub fn text(&self, at: bool) -> String {
        let line = |l: &usize| match at && *l > 0 {
            true => format!(" at line {l}"),
            false => String::new(),
        };
        match self {
            Unfit::Effects(Some(e)) => format!("its effect set is {e}"),
            Unfit::Effects(None) => "its effect set is unknown".into(),
            Unfit::Traps => "it is not trap-free".into(),
            Unfit::Trap(c) => c.text(at),
            Unfit::Recursive => "it is recursive".into(),
            Unfit::Type(who, ty, kind) => format!(
                "{who} is {ty}, {}",
                match kind {
                    Scalar::Float64 => "and WGSL has no 64-bit float",
                    Scalar::Other =>
                        "no integer, Float32, Bool, record of them or read array of either",
                }
            ),
            Unfit::Loop(l) => format!("the loop{} is no counter loop", line(l)),
            Unfit::Callee(f, l) => format!("it calls `{f}`{}, which is not a kernel", line(l)),
            Unfit::Param(p, cap) => format!("it takes `{p}` by `{cap}`"),
            Unfit::Stays(f, l) => format!("it calls `{f}`{}, whose call stays", line(l)),
        }
    }
}

/// One function's verdicts: `trap` is `None` where it is trap-free, and
/// `kernel` is a kernel's form or the first rule it fails. A kernel need not be
/// trap-free: `std/gpu` runs one whose lanes may fail a check.
#[derive(Debug, Clone)]
pub struct Verdicts {
    pub id: FnId,
    pub trap: Option<Cause>,
    pub kernel: Result<Form, Unfit>,
}

/// The verdicts of each function the root file declares, by its top frame
/// ([`crate::insight::root_frames`]), in function-table order. A kernel's
/// form joins those of its names in order, its result and its callees in
/// row order.
///
/// A function's own rows give its [`Cause`] first, in row order. Else its
/// cause is the first call, in row order, into a callee one call nearer to
/// an own cause, so following the causes ends at a row. A recursive cycle is
/// trap-free when no frame of it reaches a cause: the least fixpoint of
/// "reaches a cause" is the complement of the greatest of "trap-free", and a
/// run that traps runs a finite chain of calls to the row that traps.
pub fn table(program: &Program, world: &World) -> Vec<Verdicts> {
    let frames = crate::insight::root_frames(program, world).into_iter();
    let tops: Vec<(FnId, &Body)> = frames
        .filter(|(id, b)| !b.name.contains("@lambda") && !program.functions[id.index()].is_short())
        .collect();
    let erased = erased(program, world);
    let graph = Graph::of(program, world, &tops, Some(&erased));
    let causes = graph.causes();
    let unfit = graph.judged(program, world, &causes, Rules::Kernel);
    (tops.into_iter())
        .filter_map(|(id, b)| {
            let i = *graph.at.get(&b.id?)?;
            let (trap, mut kernel) = (causes[i].clone(), unfit[i].clone());
            // A kernel may call it, and a device has no lane's result to keep.
            if kernel.is_ok() && result(program, world, id) == Some(Type::Unit) {
                let unit = b.speech().ty(&Type::Unit).to_string();
                kernel = Err(Unfit::Type("the result".into(), unit, Scalar::Other));
            }
            Some(Verdicts { id, trap, kernel })
        })
        .collect()
}

/// The frames the root file's functions reach by direct calls and declared
/// releases, numbered in the order a walk from the root frames meets them.
struct Graph<'w> {
    at: QuickMap<FnId, usize>,
    /// Per frame, its row and body.
    frames: Vec<(FnId, &'w Body)>,
    /// Per frame, its first own cause.
    own: Vec<Option<Cause>>,
    /// Per frame, its first own cause no lane can hold.
    hard: Vec<Option<Cause>>,
    /// Per frame, each call into a frame, in row order.
    calls: Vec<Vec<Call>>,
}

/// A call into a frame: the callee as the row spells it, the line, and the
/// callee's frame.
struct Call(String, usize, usize);

impl<'w> Graph<'w> {
    /// The graph from the frames `tops`. A call row `erased` removes is no
    /// edge: the emitter runs none of it.
    fn of(
        program: &Program,
        world: &'w World,
        tops: &[(FnId, &'w Body)],
        erased: Option<&Erased>,
    ) -> Graph<'w> {
        let mut g = Graph {
            at: QuickMap::default(),
            frames: Vec::new(),
            own: Vec::new(),
            hard: Vec::new(),
            calls: Vec::new(),
        };
        for (_, b) in tops {
            if let Some(id) = b.id {
                g.node(id, b);
            }
        }
        // Each frame is pushed once, when `node` numbers it, so the walk
        // ends.
        let mut next = 0;
        let types = vyrn_frontend::types::decl_map(program);
        while let Some(&(_, b)) = g.frames.get(next) {
            (g.own[next], g.hard[next], g.calls[next]) = g.walk(program, world, &types, b, erased);
            next += 1;
        }
        g
    }

    /// The frame of row `id`, numbered the first time it is met.
    fn node(&mut self, id: FnId, b: &'w Body) -> usize {
        *self.at.entry(id).or_insert_with(|| {
            self.frames.push((id, b));
            self.own.push(None);
            self.hard.push(None);
            self.calls.push(Vec::new());
            self.frames.len() - 1
        })
    }

    /// The first own cause of `b`, the first no lane can hold, and its calls into
    /// frames, each callee numbered.
    fn walk(
        &mut self,
        program: &Program,
        world: &'w World,
        types: &QuickMap<String, TypeDecl>,
        b: &'w Body,
        erased: Option<&Erased>,
    ) -> (Option<Cause>, Option<Cause>, Vec<Call>) {
        let (mut own, mut hard): (Option<Cause>, Option<Cause>) = (None, None);
        let mut calls = Vec::new();
        let mut cause = |trap: Trap, line: usize| {
            let cause = Cause { trap, line };
            if !cause.trap.ends_a_lane() {
                hard.get_or_insert_with(|| cause.clone());
            }
            own.get_or_insert(cause);
        };
        let mut last = 0;
        // A call into a row with a body is an edge; any other is a cause.
        let mut into =
            |name: String, id: Option<FnId>, line: usize, cause: &mut dyn FnMut(Trap, usize)| {
                match id.and_then(|id| Some((id, world.body_at(id)?))) {
                    Some((id, callee)) => calls.push(Call(name, line, self.node(id, callee))),
                    None => cause(Trap::Unbuilt(name), line),
                }
            };
        for (s, _) in rows(&b.stmts) {
            last = line_of(s, b).unwrap_or(last);
            let rhs = match s {
                St::Trap => {
                    cause(Trap::Explicit(None), last);
                    continue;
                }
                St::Check(c) if c.runs() => {
                    cause(Trap::Kept(crate::insight::guarded(&c.guard, c.rule)), last);
                    continue;
                }
                _ if erased.is_some_and(|e| e.erases(world, s)) => continue,
                St::Let(_, rhs) | St::Do { rhs, .. } => rhs,
                _ => continue,
            };
            if backtracks(rhs) {
                cause(Trap::Backtracks, last);
            }
            if unstated(world, types, b, rhs) {
                cause(Trap::Kept("where rule"), last);
            }
            let Rhs::Call { callee, .. } = rhs else {
                continue;
            };
            match reach(program, world, b, rhs) {
                Reach::Free => {}
                Reach::Traps(t) => cause(t, last),
                Reach::Runs(id) => into(b.speech().name(callee), id, last, &mut cause),
            }
        }
        // A name's declared releases run where it is released, and a copy runs
        // the `impl Copy` of each part. A generic one runs one of its
        // instances, and none where the program makes no value of its type.
        let mut declared = |r: &String, line: usize| {
            let f = world.fn_id(r);
            let generic = f.and_then(|f| program.functions.get(f.index()));
            match generic.filter(|d| !d.type_params.is_empty()) {
                Some(_) => (f.into_iter().flat_map(|f| world.instances_of(f)))
                    .for_each(|i| into(b.speech().name(r), Some(i), line, &mut cause)),
                None => into(b.speech().name(r), f, line, &mut cause),
            }
        };
        for info in b.names.iter().filter(|i| !i.borrow) {
            info.runs.iter().for_each(|r| declared(r, info.line));
        }
        crate::core::each_copied(b, &mut |i| {
            i.copies.iter().for_each(|r| declared(r, i.line));
        });
        (own, hard, calls)
    }

    /// Per frame, the frames it calls.
    fn edges(&self) -> Vec<Vec<usize>> {
        (self.calls.iter())
            .map(|cs| cs.iter().map(|c| c.2).collect())
            .collect()
    }

    /// Each frame's first cause: its own, else the first call into a frame
    /// one call nearer to an own cause.
    fn causes(&self) -> Vec<Option<Cause>> {
        let edges = self.edges();
        let start = self
            .own
            .iter()
            .map(|c| Dist(c.as_ref().map(|_| 0)))
            .collect();
        let dist = crate::fixpoint::solve(start, &edges);
        (0..self.own.len())
            .map(|i| match (&self.own[i], dist[i].0) {
                (Some(c), _) => Some(c.clone()),
                (None, None) => None,
                (None, Some(d)) => {
                    // At the fixpoint a distance is one more than a callee's,
                    // the one whose join set it last.
                    let Call(name, line, to) = (self.calls[i].iter())
                        .find(|c| dist[c.2].0 == Some(d - 1))
                        .expect("a frame at distance d calls one at d - 1");
                    let full = vyrn_frontend::ast::full_name(&self.frames[*to].1.name);
                    let free = full.is_some_and(|full| {
                        (self.frames.iter().zip(&dist))
                            .any(|((_, b), d)| b.name == full && d.0.is_none())
                    });
                    let trap = match free {
                        true => Trap::Default(name.clone()),
                        false => Trap::Callee(name.clone()),
                    };
                    Some(Cause { trap, line: *line })
                }
            })
            .collect()
    }
}

/// Whether `rhs` is a `=~` over a pattern that backtracks
/// ([`vyrn_frontend::regex::backtracks`]).
pub fn backtracks(rhs: &Rhs) -> bool {
    use vyrn_frontend::core::{Lit, Op, Val};
    match rhs {
        Rhs::Prim(Op::Bin(vyrn_frontend::ast::BinOp::Match), args, _) => {
            matches!(args.get(1), Some(Val::Lit(Lit::Str(p))) if vyrn_frontend::regex::backtracks(p))
        }
        _ => false,
    }
}

/// Whether the build checks a type's rule at the call `rhs` of `b` where no
/// row says so: at the constructor of a type over a string or an array, which
/// no check row states, and at an argument that is a borrow, which no
/// constructor takes.
pub(crate) fn unstated(
    world: &World,
    types: &QuickMap<String, TypeDecl>,
    b: &Body,
    rhs: &Rhs,
) -> bool {
    use vyrn_frontend::core::{check::integer_rule, Arg};
    let Rhs::Call {
        callee, kind, args, ..
    } = rhs
    else {
        return false;
    };
    match kind {
        Callee::Named => (vyrn_frontend::validate::of(types.get(callee.as_str())))
            .is_some_and(|d| !integer_rule(d) && !matches!(d.base, Type::Record(_))),
        Callee::Fn(_) => {
            let to = world.called(rhs).and_then(|id| world.body_at(id));
            let params = to
                .iter()
                .flat_map(|to| to.params.iter().map(move |p| (to, p)));
            params.zip(args).any(|((to, p), (a, _))| {
                let Arg::Val(Val::Name(n)) = a else {
                    return false;
                };
                let (from, to) = (&b.names[n.index()].ty, &to.names[p.index()].ty);
                vyrn_frontend::validate::required(from, to, types).is_some()
            })
        }
        _ => false,
    }
}

/// Whether the call `rhs` of `b` may trap: by itself, or by a check or a trap of a
/// body its calls reach. A function that reaches itself may, so the answer is the
/// same whichever function is asked first.
pub(crate) fn call_traps(world: &World, b: &Body, rhs: &Rhs) -> bool {
    call_traps_under(world, b, rhs, &mut Vec::new())
}

fn call_traps_under(world: &World, b: &Body, rhs: &Rhs, open: &mut Vec<FnId>) -> bool {
    if !matches!(rhs, Rhs::Call { .. }) {
        return backtracks(rhs);
    }
    let Some(effects) = world.call_effects(rhs) else {
        return true;
    };
    if effects.has(Effect::Trap) || unstated(world, world.ownership.proto.types(), b, rhs) {
        return true;
    }
    let runs = match rhs {
        Rhs::Call {
            kind: Callee::Fn(_),
            ..
        } => world.called(rhs),
        Rhs::Call {
            kind: Callee::Bound,
            callee,
            ..
        } => world.fn_id(callee),
        _ => return false,
    };
    runs.is_none_or(|f| fn_traps(world, f, open))
}

fn fn_traps(world: &World, f: FnId, open: &mut Vec<FnId>) -> bool {
    let (Some(body), Some(Some(s))) = (world.body_at(f), world.bodies.get(&f)) else {
        return true;
    };
    if let Some(t) = s.traps.get() {
        return *t;
    }
    if open.contains(&f) {
        return true;
    }
    open.push(f);
    let traps = rows(&body.stmts).any(|(row, _)| match row {
        St::Trap => true,
        St::Check(c) => c.runs(),
        St::Let(_, rhs) | St::Do { rhs, .. } => call_traps_under(world, body, rhs, open),
        _ => false,
    });
    open.pop();
    *s.traps.get_or_init(|| traps)
}

/// What a call row does about traps.
enum Reach {
    /// It cannot trap: a builtin without the `trap` atom, a constructor, or
    /// an extern the runtime implements on every target.
    Free,
    /// It may trap by itself.
    Traps(Trap),
    /// It runs the body of this row, or of no row the core built.
    Runs(Option<FnId>),
}

/// What the call `rhs` of `b` does about traps. `rhs` is a [`Rhs::Call`].
fn reach(program: &Program, world: &World, b: &Body, rhs: &Rhs) -> Reach {
    let Rhs::Call { callee, kind, .. } = rhs else {
        return Reach::Free;
    };
    let name = || b.speech().name(callee);
    let intrinsic = (program.intrinsics().iter()).find(|f| f.name == *callee);
    let traps = intrinsic.and_then(crate::effects::declared);
    if atom(callee) == Some(Effect::Trap) || traps.is_some_and(|e| e.has(Effect::Trap)) {
        // The loader stamps each `panic`, which no source spells so.
        let said = if vyrn_frontend::ast::is_panic(callee) {
            PANIC.to_string()
        } else {
            name()
        };
        return Reach::Traps(Trap::Explicit(Some(said)));
    }
    match kind {
        Callee::Value(_) | Callee::Bound => Reach::Traps(Trap::Value),
        // A task runs its call, which no one body states.
        Callee::Method | Callee::Projection | Callee::Fork(_) => {
            Reach::Traps(Trap::Unbuilt(name()))
        }
        Callee::Fn(f) => match program.functions.get(f.index()) {
            Some(d) if d.is_extern => Reach::Traps(Trap::Extern(name())),
            _ => Reach::Runs(world.called(rhs)),
        },
        Callee::Builtin | Callee::Reserved | Callee::Ctor | Callee::Named | Callee::Proven => {
            Reach::Free
        }
    }
}

/// The trap-free verdict of every frame the root file's frames, lambdas
/// included, reach by calls, which [`TrapFree::traps`] reads per call row.
pub struct TrapFree<'w> {
    program: &'w Program,
    world: &'w World,
    free: QuickMap<FnId, bool>,
}

impl<'w> TrapFree<'w> {
    pub fn of(program: &'w Program, world: &'w World) -> TrapFree<'w> {
        let tops = crate::insight::root_frames(program, world);
        let graph = Graph::of(program, world, &tops, None);
        let causes = graph.causes();
        let free = (graph.at.iter())
            .map(|(id, i)| (*id, causes[*i].is_none()))
            .collect();
        TrapFree {
            program,
            world,
            free,
        }
    }

    /// Whether the call `rhs`, a row of a frame [`TrapFree::of`] walked, may
    /// trap. A call into a frame the walk did not reach may.
    pub fn traps(&self, b: &Body, rhs: &Rhs) -> bool {
        match reach(self.program, self.world, b, rhs) {
            Reach::Free => false,
            Reach::Traps(_) | Reach::Runs(None) => true,
            Reach::Runs(Some(id)) => !self.free.get(&id).copied().unwrap_or(false),
        }
    }
}

/// A frame's distance in calls to its nearest own cause; `None` where it
/// reaches none. A join takes the nearer distance, so the order is the
/// reverse of the distances, and every value is the length of a call path
/// to an own cause: a distance only falls, and never below the shortest
/// path's, so the joins end.
struct Dist(Option<u32>);

impl crate::fixpoint::Lattice for Dist {
    fn join(&mut self, callee: &Dist) -> bool {
        let Some(via) = callee.0.map(|d| d + 1) else {
            return false;
        };
        if self.0.is_some_and(|d| d <= via) {
            return false;
        }
        self.0 = Some(via);
        true
    }
}

/// What [`Graph::judged`] holds a frame to beside an empty effect set and no
/// cycle: a kernel's types and traps, or an erased call's `read` parameters
/// and no trap. An erased call needs no form, so its frames pass as
/// [`Form::Native`].
#[derive(Clone, Copy)]
enum Rules {
    Kernel,
    Erased,
}

impl Graph<'_> {
    /// Each frame's form, or the first rule it fails under `rules`. Frames
    /// go by component, callees first, so each callee is judged before its
    /// callers; a frame of a cycle fails by its own rules or by the cycle.
    fn judged(
        &self,
        program: &Program,
        world: &World,
        causes: &[Option<Cause>],
        rules: Rules,
    ) -> Vec<Result<Form, Unfit>> {
        let edges = self.edges();
        let mut out: Vec<Result<Form, Unfit>> = vec![Ok(Form::Native); self.frames.len()];
        for comp in crate::fixpoint::components(&edges).iter() {
            let cyclic = crate::fixpoint::Components::cyclic(comp, &edges);
            for &i in comp {
                let (id, b) = self.frames[i];
                let own = || match rules {
                    Rules::Kernel => kernel_form(world, b, result(program, world, id)),
                    Rules::Erased => unfit_param(program, world, id).map_or(Ok(Form::Native), Err),
                };
                let called = |c: &Call| match rules {
                    Rules::Kernel => Unfit::Callee(c.0.clone(), c.1),
                    Rules::Erased => Unfit::Stays(c.0.clone(), c.1),
                };
                // The first call into a frame that fails, else every
                // callee's form joined in row order.
                let callees = |own: Form| {
                    (self.calls[i].iter()).try_fold(own, |f, c| match &out[c.2] {
                        Ok(g) => Ok(f.join(g)),
                        Err(_) => Err(called(c)),
                    })
                };
                let traps = Effects::of(Effect::Trap);
                let beside = |e: Effects| match rules {
                    Rules::Kernel => e.minus(traps),
                    Rules::Erased => e,
                };
                let trap = match rules {
                    Rules::Kernel => self.hard[i].clone().map(Unfit::Trap),
                    Rules::Erased => causes[i].as_ref().map(|_| Unfit::Traps),
                };
                out[i] = match (world.state_use(id).map(|u| done(u.effects)), trap) {
                    (Some(e), _) if !beside(e).is_pure() => Err(Unfit::Effects(Some(e))),
                    (None, _) => Err(Unfit::Effects(None)),
                    (_, Some(trap)) => Err(trap),
                    _ if cyclic => Err(Unfit::Recursive),
                    _ => own()
                        .and_then(|f| unbounded_loop(b).map_or(Ok(f), |l| Err(Unfit::Loop(l))))
                        .and_then(callees),
                };
            }
        }
        out
    }
}

/// `e` without `unbounded`, which a frame's own loops and cycles answer for after
/// elision, with their line.
fn done(e: Effects) -> Effects {
    e.minus(Effects::of(vyrn_frontend::effects::Effect::Unbounded))
}

/// The calls the emitter removes: each call row for its effect into a
/// function that, after elision, has an empty effect set, takes every
/// parameter by `read`, is trap-free, is in no cycle of the call graph, runs
/// only counter loops and calls only such functions. Such a call writes
/// nothing the caller can see, traps on no row and ends, so the program
/// without it prints the same. A call row for its effect binds no result, and
/// its argument rows stay.
#[derive(Debug, Default)]
pub struct Erased {
    /// Per row a call for its effect runs: `None` where its calls are
    /// erased, else the first rule it fails.
    at: QuickMap<FnId, Option<Unfit>>,
}

impl Erased {
    /// Whether the emitter removes the row `s`.
    pub fn erases(&self, world: &World, s: &St) -> bool {
        !self.at.is_empty()
            && matches!(
                effect_call(world, s).map(|f| self.at.get(&f)),
                Some(Some(None))
            )
    }

    /// Why the call row `s` stays: the callee and the first rule it fails.
    /// `None` for an erased row and a row that is no call for its effect.
    pub fn stays(&self, world: &World, s: &St) -> Option<(FnId, &Unfit)> {
        let f = effect_call(world, s)?;
        Some((f, self.at.get(&f)?.as_ref()?))
    }
}

/// The row the call `s` runs, where `s` is a direct call for its effect.
fn effect_call(world: &World, s: &St) -> Option<FnId> {
    let St::Do {
        rhs: rhs @ Rhs::Call {
            kind: Callee::Fn(_),
            ..
        },
        ..
    } = s
    else {
        return None;
    };
    world.called(rhs)
}

/// The judgment of every row a call row for its effect runs, in the bodies
/// the World serves ([`Erased`]). Only a row with an empty effect set and
/// `read` parameters is walked: any other fails by those rules alone, and
/// every row it reaches has an empty set too. A generator's program, which runs
/// once, removes no row.
pub fn erased(program: &Program, world: &World) -> Erased {
    if program.host.gen {
        return Erased {
            at: QuickMap::default(),
        };
    }
    let mut called: Vec<FnId> = Vec::new();
    for b in world.stated() {
        for (s, _) in rows(&b.stmts) {
            if let Some(f) = effect_call(world, s).filter(|f| !called.contains(f)) {
                called.push(f);
            }
        }
    }
    called.sort_by_key(|f| f.index());
    let mut at = QuickMap::default();
    let mut tops = Vec::new();
    for f in called {
        let local = match world.state_use(f).map(|u| done(u.effects)) {
            Some(e) if !e.is_pure() => Some(Unfit::Effects(Some(e))),
            None => Some(Unfit::Effects(None)),
            Some(_) => unfit_param(program, world, f),
        };
        match (local, world.body_at(f)) {
            (None, Some(b)) => tops.push((f, b)),
            (local, _) => _ = at.insert(f, local.or(Some(Unfit::Effects(None)))),
        }
    }
    let graph = Graph::of(program, world, &tops, None);
    let causes = graph.causes();
    let unfit = graph.judged(program, world, &causes, Rules::Erased);
    for (f, b) in tops {
        let i = b.id.and_then(|id| graph.at.get(&id).copied());
        at.insert(
            f,
            i.map_or(Some(Unfit::Effects(None)), |i| unfit[i].clone().err()),
        );
    }
    Erased { at }
}

/// The first parameter of row `id` a call may write or take.
fn unfit_param(program: &Program, world: &World, id: FnId) -> Option<Unfit> {
    let row = world.fn_rows().get(id.index());
    let f = row.and_then(|r| r.generic.as_ref()).map_or(id, |(g, _)| *g);
    let params = &program.functions.get(f.index())?.params;
    (params.iter())
        .find(|p| p.capability != vyrn_frontend::ast::Capability::Read)
        .map(|p| Unfit::Param(p.name.to_string(), p.capability.word()))
}

/// The source line of the row `s` of `b`; `None` for a row without one.
pub fn line_of(s: &St, b: &Body) -> Option<usize> {
    let line = match s {
        St::Let(n, _) => b.names[n.index()].line,
        St::Do { line, .. } | St::Store { line, .. } | St::Drop(_, _, line, _) => *line,
        St::Check(c) => c.site.line,
        _ => 0,
    };
    (line > 0).then_some(line)
}

/// Each scalar and array a value of `ty` holds, by the fields that lead to it: one with no
/// field where `ty` is no record. A kernel takes a record as these. They stand in memory order,
/// which two records of the same fields share whatever order each declares.
pub fn leaves(ty: &Type, types: &dyn vyrn_frontend::types::Decls) -> Vec<(Vec<String>, Type)> {
    let Some(fields) = vyrn_frontend::types::record_fields(ty, types) else {
        return vec![(Vec::new(), ty.clone())];
    };
    (vyrn_frontend::layout::in_layout_order(&fields, types).iter())
        .flat_map(|(f, _)| {
            (leaves(&f.ty, types).into_iter()).map(|(mut path, leaf)| {
                path.insert(0, f.name.clone());
                (path, leaf)
            })
        })
        .collect()
}

/// The field of a union that says which case it is, and the one of its word `k`, in a path of
/// [`cells`]. No field of a program starts with `@`.
pub const CASE: &str = "@case";
pub fn word(k: usize) -> String {
    format!("@{k}")
}

/// Which `Int64` of a union the field `name` of it is: its case, or a word.
pub fn cell_of(name: &str) -> Option<usize> {
    match name {
        CASE => Some(0),
        _ => name.strip_prefix('@')?.parse().ok().map(|k: usize| k + 1),
    }
}

/// The field of a fixed array that is its element `k`, in a path of [`cells`].
pub fn item(k: usize) -> String {
    format!("[{k}]")
}

/// The element of a fixed array that the field `name` of it is.
pub fn item_of(name: &str) -> Option<usize> {
    name.strip_prefix('[')?.strip_suffix(']')?.parse().ok()
}

/// The element type and the length of the fixed array `ty`.
pub fn fixed(ty: &Type, types: &dyn vyrn_frontend::types::Decls) -> Option<(Type, usize)> {
    match vyrn_frontend::types::resolve(ty, types).as_inline() {
        Some((Intrinsic::ArrayN, e, n)) => Some((e.clone(), n)),
        _ => None,
    }
}

/// [`leaves`] of a `ty` in memory, where a union is its case and then its words, each an `Int64`,
/// and a fixed array is its elements. A union with a payload in a box of its own is one leaf.
pub fn cells(ty: &Type, types: &dyn vyrn_frontend::types::Decls) -> Vec<(Vec<String>, Type)> {
    cells_to(ty, types, usize::MAX)
}

/// The most numbers of a fixed array a device takes as numbers: those of a matrix of 4 by 4. It
/// takes a longer one, or one it changes, as an array, of which it binds few.
const CARRIED: usize = 16;

/// [`cells`] of what a device takes of a value the program holds, with a fixed array as one where
/// it has more than [`CARRIED`] of them or `changes` its path.
pub fn captured(
    ty: &Type,
    types: &dyn vyrn_frontend::types::Decls,
    changes: &dyn Fn(&[String]) -> bool,
) -> Vec<(Vec<String>, Type)> {
    let inside = |(path, leaf): (Vec<String>, Type)| {
        let all = cells(&leaf, types);
        if fixed(&leaf, types).is_some() && (all.len() > CARRIED || changes(&path)) {
            return vec![(path, leaf)];
        }
        (all.into_iter())
            .map(|(below, t)| ([&path[..], &below].concat(), t))
            .collect()
    };
    leaves(ty, types).into_iter().flat_map(inside).collect()
}

/// [`cells`] with the first `most` elements of each fixed array.
fn cells_to(
    ty: &Type,
    types: &dyn vyrn_frontend::types::Decls,
    most: usize,
) -> Vec<(Vec<String>, Type)> {
    let mut out = Vec::new();
    for (path, leaf) in leaves(ty, types) {
        let below = |f: String| [&path[..], &[f]].concat();
        if let Some((elem, n)) = fixed(&leaf, types) {
            let inside = cells_to(&elem, types, most);
            for k in 0..n.min(most) {
                let path = below(item(k));
                out.extend(
                    inside
                        .iter()
                        .map(|(p, t)| ([&path[..], p].concat(), t.clone())),
                );
            }
            continue;
        }
        match words(&leaf, types) {
            None => out.push((path, leaf)),
            Some(n) => {
                let all = std::iter::once(CASE.to_string()).chain((0..n).map(word));
                out.extend(all.map(|f| (below(f), Type::Int)));
            }
        }
    }
    out
}

/// How many words the payloads of the union `ty` take; `None` where it is none, or one of
/// them has a box.
fn words(ty: &Type, types: &dyn vyrn_frontend::types::Decls) -> Option<usize> {
    use vyrn_frontend::layout::{payload_boxed, payload_words};
    let Type::Enum(cases) = vyrn_frontend::types::resolve(ty, types) else {
        return None;
    };
    let held = |t: &Type| vyrn_frontend::types::resolve(t, types);
    let boxed = |t: &Type| {
        t.is_string() || payload_boxed(t, types) || matches!(held(t), Type::Fn(..) | Type::Lazy(_))
    };
    (!cases.iter().any(|c| c.payload.iter().any(boxed))).then(|| {
        let taken = |c: &vyrn_frontend::ast::EnumVariant| {
            c.payload.iter().map(|t| payload_words(t, types)).sum()
        };
        cases.iter().map(taken).max().unwrap_or(0)
    })
}

/// The form of the frame `b` of row `id` by its own types, the names in order
/// and then the result, or the first whose type no kernel holds.
fn kernel_form(world: &World, b: &Body, returns: Option<Type>) -> Result<Form, Unfit> {
    let decls = world.ownership.proto.types();
    let resolve = |t: &Type| vyrn_frontend::types::resolve(t, decls);
    let scalar = |t: &Type| match resolve(t) {
        Type::Bool | Type::IntN { bits: 32, .. } => Ok(Form::Native),
        t @ Type::IntN { bits: 8 | 16, .. } => Ok(Form::Packed(b.speech().ty(&t).to_string())),
        t @ (Type::Int | Type::IntN { bits: 64, .. }) => {
            Ok(Form::Emulated(b.speech().ty(&t).to_string()))
        }
        t @ Type::Float32 => Ok(Form::Emulated(b.speech().ty(&t).to_string())),
        Type::Float => Err(Scalar::Float64),
        _ => Err(Scalar::Other),
    };
    // A record of numbers alone: an element, or a result.
    let numbers = |t: &Type| {
        (cells_to(t, decls, 1).iter())
            .try_fold(Form::Native, |f, (_, leaf)| Ok(f.join(&scalar(leaf)?)))
    };
    let mut form = Form::Native;
    for (i, info) in b.names.iter().enumerate() {
        let ty = resolve(&info.ty);
        let read =
            !matches!(&info.borrow_kind, Some(BorrowKind::Param { cap, .. }) if *cap != "read");
        // An array is a borrow or a parameter, alone or in a record.
        let lent = info.borrow || b.params.iter().any(|p| p.index() == i);
        let kind = cells_to(&ty, decls, 1)
            .iter()
            .try_fold(Form::Native, |f, (_, leaf)| {
                let leaf = resolve(leaf);
                match leaf.elem().filter(|_| leaf.is_seq()) {
                    Some(_) if !(lent && read) => Err(Scalar::Other),
                    Some(e) => Ok(f.join(&numbers(e)?)),
                    None => Ok(f.join(&scalar(&leaf)?)),
                }
            });
        match kind {
            Ok(f) => form = form.join(&f),
            Err(kind) => {
                let n = vyrn_frontend::core::Name(i as u32);
                let who = match info.source.starts_with('@') {
                    true => b.spoken(n).into_owned(),
                    false => format!("`{}`", b.spoken(n)),
                };
                return Err(Unfit::Type(who, b.speech().ty(&info.ty).to_string(), kind));
            }
        }
    }
    let said = |t: &Type| b.speech().ty(t).to_string();
    match returns {
        Some(Type::Unit) => Ok(form),
        Some(t) => match numbers(&t) {
            Ok(f) => Ok(form.join(&f)),
            Err(kind) => Err(Unfit::Type("the result".into(), said(&t), kind)),
        },
        None => Err(Unfit::Type(
            "the result".into(),
            "unknown".into(),
            Scalar::Other,
        )),
    }
}

/// The result type of row `id`, with an instance's type arguments in place.
pub fn result(program: &Program, world: &World, id: FnId) -> Option<Type> {
    let row = world.fn_rows().get(id.index());
    let (f, args) = match row.and_then(|r| r.generic.as_ref()) {
        Some((g, args)) => (*g, args.iter().cloned().collect()),
        None => (id, QuickMap::default()),
    };
    (program.functions.get(f.index())).map(|f| vyrn_frontend::types::substitute(&f.ret, &args))
}

/// The first loop of `b` that may not end, at its first line: no counter
/// loop, and no measure. A measure ends its loop: the typed judgment refuses
/// a program whose measure the demanded walk does not prove.
pub(crate) fn unbounded_loop(b: &Body) -> Option<usize> {
    let open = rows(&b.stmts).find_map(|(s, _)| open_loop(s, b))?;
    let line = rows(open).find_map(|(s, _)| line_of(s, b));
    Some(line.unwrap_or(0))
}

/// The rows of the loop `s` of `b` where it may not end ([`unbounded_loop`]).
pub(crate) fn open_loop<'b>(s: &'b St, b: &Body) -> Option<&'b [St]> {
    let measured = |i: &Option<Box<Invariant>>| i.as_ref().is_some_and(|i| i.measure.is_some());
    match s {
        St::Loop {
            body, invariant, ..
        } if !measured(invariant) && !crate::elide::counter_loop(body, &b.names) => Some(body),
        _ => None,
    }
}
