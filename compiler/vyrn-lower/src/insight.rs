//! What a function costs, line by line: the allocations, copies, growing
//! builtins and checks the decided core carries, for `vyrn why --cost`.
//!
//! The table reads the bodies an emitter reads ([`World::body_at`]), so it
//! shows the check verdicts the emitter acts on. A fact sits at the line of
//! the row that carries it. Order is the source's: line, then the row's
//! position among that line's facts.

use std::collections::BTreeMap;

use vyrn_frontend::ast::BinOp;
use vyrn_frontend::ast::{FnId, Program};
use vyrn_frontend::core::check::{Guard, Raises, Why};
use vyrn_frontend::core::{
    rows, Body, BorrowKind, Callee, Copied, Ctor, Lit, Made, Name, NameInfo, Op, Place, Rhs, Span,
    St, Val,
};
use vyrn_frontend::trap::Rule;

use vyrn_frontend::symbols::{
    CheckProof, ContractNote, CostItem, CostLine, FnCost, FnNote, Ground,
};

use crate::elide::Proof;
use crate::facts::{Premise, Src};
use crate::verdict::Erased;
use crate::World;

/// One cost a core row carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fact {
    pub line: u32,
    /// The fact's position among this body's facts on `line`, from 0.
    pub ordinal: u32,
    /// How many loops enclose the row.
    pub depth: u32,
    /// The expression the fact costs at ([`St::span`]; a check's is [`Check::span`]).
    ///
    /// [`Check::span`]: vyrn_frontend::core::check::Check::span
    pub span: Span,
    pub kind: Kind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// The row makes a fresh block every time it runs: the type it makes,
    /// spelled.
    Alloc(String, &'static str),
    /// A rebuilding builtin (`push`, `tally`, `reserve`): a block only when
    /// the capacity runs out. The payload is the builtin's name.
    Grows(String),
    /// A copy: the type it copies, spelled, and why the core made it where
    /// the reader wrote none (empty when the reader wrote it).
    Copy { ty: String, why: &'static str },
    Check {
        /// What the check guards: `index`, `slice`, `division`, `shift`,
        /// `where rule` or `where clause`.
        what: &'static str,
        kept: bool,
        /// A kept check of a module the manifest's `proved` key names, which
        /// the program is refused for ([`World::proves`]).
        refused: bool,
        /// A kept check's reason in source terms; empty when no pass gave one.
        why: String,
        /// The reason as a hover says it.
        brief: Brief,
    },
    /// A call into a function outside the root file whose effect set holds
    /// `alloc`. Its blocks count at this line: the callee, and its file.
    Enters(String, String),
    /// A call for its effect into a function with a result clause that the
    /// emitter keeps ([`crate::verdict::Erased`]): the callee, and the first
    /// rule it fails.
    Stays(String, String),
    /// A call for its effect the emitter erases ([`crate::verdict::Erased`]):
    /// the callee.
    Erased(String),
    /// A `=~` over a pattern no DFA matches, which runs `std/regex`'s
    /// backtracking search ([`crate::verdict::backtracks`]).
    Backtracks,
    /// An operation of a vector that wasm has no one instruction for
    /// ([`vyrn_frontend::vector::several`]): the operation, and what it costs.
    Several(String, &'static str),
    /// A call or a store whose callee's result clause holds only under a
    /// bound (`where K: LawfulHash => ..`) the call's types do not meet: the
    /// callee as spelled, and the bound and the type no impl gives it.
    Unstated(String, String),
    /// A call whose kernel reads an array no device holds ([`crate::sends`]), so each run copies
    /// it there: the array's name.
    Sends(String),
}

/// Why a check stays, in one line, and the clause that would remove it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Brief {
    pub why: String,
    pub fix: Option<String>,
}

/// What a fact does, in the order a reader asks: what is copied, what is
/// allocated, what is entered, what grows, what is checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Verb {
    Copies,
    Allocates,
    Enters,
    Grows,
    Keeps,
    /// A kept check that a `proved` module refuses.
    Refuses,
    /// A call into a function with a result clause that is not erased.
    Stays,
    /// A check the compiler proved: the editor's proof glyph only.
    Proves,
    /// A call the emitter erases: the editor's proof glyph only.
    Erases,
    /// A `=~` that backtracks.
    Backtracks,
    /// An operation of a vector that takes several instructions.
    Several,
    /// A call whose result clause holds only under a bound its types do not
    /// meet, so it states nothing here.
    Unstated,
    /// A call whose kernel gets a copy of an array.
    Sends,
}

impl Verb {
    /// The verb's key: a profile's sites ([`crate::profile`]) name a row by it.
    pub fn word(self) -> &'static str {
        match self {
            Verb::Copies => "copies",
            Verb::Allocates => "allocates",
            Verb::Enters => "enters",
            Verb::Grows => "grows",
            Verb::Keeps => "check kept",
            Verb::Refuses => "check refused",
            Verb::Stays => "call kept",
            Verb::Proves => "check proved",
            Verb::Erases => "call erased",
            Verb::Backtracks => "backtracks",
            Verb::Several => "several instructions",
            Verb::Unstated => "clause unstated",
            Verb::Sends => "sent to a device",
        }
    }

    /// Whether the row is a proof, which only the editor shows: `why --proofs`
    /// prints the proofs themselves.
    pub fn proves(self) -> bool {
        matches!(self, Verb::Proves | Verb::Erases)
    }

    /// Whether a row of this verb can make a block, so a profile counts its
    /// runs.
    pub fn blocks(self) -> bool {
        !matches!(
            self,
            Verb::Keeps
                | Verb::Refuses
                | Verb::Stays
                | Verb::Proves
                | Verb::Erases
                | Verb::Backtracks
                | Verb::Several
                | Verb::Unstated
                | Verb::Sends
        )
    }
}

impl Kind {
    /// The verb a fact prints under.
    pub fn verb(&self) -> Option<Verb> {
        match self {
            Kind::Erased(_) => Some(Verb::Erases),
            Kind::Copy { .. } => Some(Verb::Copies),
            Kind::Alloc(..) => Some(Verb::Allocates),
            Kind::Enters(..) => Some(Verb::Enters),
            Kind::Grows(_) => Some(Verb::Grows),
            Kind::Stays(..) => Some(Verb::Stays),
            Kind::Backtracks => Some(Verb::Backtracks),
            Kind::Several(..) => Some(Verb::Several),
            Kind::Unstated(..) => Some(Verb::Unstated),
            Kind::Sends(_) => Some(Verb::Sends),
            Kind::Check { kept, refused, .. } => match (kept, refused) {
                (_, true) => Some(Verb::Refuses),
                (true, false) => Some(Verb::Keeps),
                (false, false) => Some(Verb::Proves),
            },
        }
    }
}

/// Every fact of the frame `body`, ordered by line and then by the row's
/// position. A row with no source line (line 0) carries none. A lifted
/// lambda is a frame of its own ([`root`] joins it to its function).
pub fn facts(program: &Program, body: &Body, world: &World, erased: &Erased) -> Vec<Fact> {
    let mut out: Vec<Fact> = Vec::new();
    for (s, depth) in rows(&body.stmts) {
        let span = || match s {
            St::Check(c) => c.span,
            s => s.span(&body.names),
        };
        if let Some((line, kind)) = row(s, body, world, erased) {
            out.push(Fact {
                line,
                ordinal: 0,
                depth,
                span: span(),
                kind,
            });
        }
        if let Some((line, kind, at)) = unstated(program, s, body, world) {
            out.push(Fact {
                line,
                ordinal: 0,
                depth,
                span: at.unwrap_or_else(span),
                kind,
            });
        }
    }
    number(&mut out);
    out
}

/// What the row `s` of `body` costs, and the source line it costs at. A row
/// with no source line (line 0) costs nothing. `erased` is the program's
/// [`crate::verdict::erased`].
pub fn row(s: &St, body: &Body, world: &World, erased: &Erased) -> Option<(u32, Kind)> {
    let named = |f: FnId| Some(world.fn_rows().get(f.index())?.name.as_str());
    let (line, kind) = match s {
        St::Let(n, rhs) => (
            body.names[n.index()].line,
            row_kind(rhs, &body.names, Some(*n), world, body),
        ),
        St::Do {
            rhs: rhs @ Rhs::Call { callee, .. },
            line,
            ..
        } => (
            *line,
            row_kind(rhs, &body.names, None, world, body).or_else(|| {
                if erased.erases(world, s) {
                    return Some(Kind::Erased(body.spelled(callee).to_string()));
                }
                let (f, unfit) = erased.stays(world, s)?;
                world.body_at(f)?.ensures.as_ref()?;
                Some(Kind::Stays(
                    body.spelled(callee).to_string(),
                    unfit.text(true),
                ))
            }),
        ),
        St::Do { rhs, line, .. } => (*line, row_kind(rhs, &body.names, None, world, body)),
        St::Check(c) => (
            c.site.line,
            Some(Kind::Check {
                what: guarded(&c.guard, c.rule),
                kept: c.runs(),
                refused: c.runs() && world.proves(body),
                why: match c.runs() {
                    true => said(&c.why, body, &named),
                    false => String::new(),
                },
                brief: match c.runs() {
                    true => brief(&c.why, body, c.site.line, &named),
                    false => Brief::default(),
                },
            }),
        ),
        _ => return None,
    };
    kind.filter(|_| line > 0).map(|k| (line as u32, k))
}

/// Where the row `s` of `body` calls a function, or stores into a map, whose
/// result clause holds only under a bound the call's types do not meet: the
/// line, the callee with the missing impl ([`Kind::Unstated`]), and for a
/// store, which spans no expression, the span of the name it writes through.
fn unstated(
    program: &Program,
    s: &St,
    body: &Body,
    world: &World,
) -> Option<(u32, Kind, Option<Span>)> {
    let missing = |ty: &vyrn_frontend::ast::Type, b: &str| {
        format!("it holds only where `{ty}: {b}`, and no impl gives `{ty}` that")
    };
    let mut at = None;
    let (line, callee, why) = match s {
        St::Let(n, rhs @ Rhs::Call { callee, .. }) => {
            let (ty, b) = world.body_at(world.called(rhs)?)?.unmet.as_ref()?;
            let line = body.names[n.index()].line;
            (line, body.spelled(callee).to_string(), missing(ty, b))
        }
        St::Do {
            rhs: rhs @ Rhs::Call { callee, .. },
            line,
            ..
        } => {
            let (ty, b) = world.body_at(world.called(rhs)?)?.unmet.as_ref()?;
            (*line, body.spelled(callee).to_string(), missing(ty, b))
        }
        St::Store {
            place: Place::Key(m, _),
            line,
            col,
            ..
        } => {
            let Place::Name(m) = &**m else { return None };
            let name = &body.names[m.index()];
            let (callee, ty, b) = crate::fact_flow::store_unmet(program, &name.ty)?;
            if *col > 0 {
                let end = (*line, col + body.spoken(*m).len());
                at = Some(Span {
                    start: (*line, *col),
                    end,
                });
            }
            (*line, callee, missing(&ty, &b))
        }
        _ => return None,
    };
    (line > 0).then(|| (line as u32, Kind::Unstated(callee, why), at))
}

/// What `guard` protects, in the words the hints use.
pub(crate) fn guarded(guard: &Guard, rule: Raises) -> &'static str {
    match guard {
        Guard::Index(..) | Guard::Span(..) => "index",
        Guard::Range(..) => "slice",
        Guard::NonZero(_) | Guard::NoOverflow(..) => "division",
        Guard::Below(..) if rule == Raises::Row(Rule::ShiftRange) => "shift",
        Guard::Below(..) => "index",
        Guard::Rule(_) | Guard::Scalar(..) => "where rule",
        Guard::Clause { .. } => "where clause",
    }
}

/// A kept check's reason, over the names the body's source spells: what the
/// check needs, why the compiler cannot show it, and what would let it drop
/// the check, where something would. `named` answers the linked name of a
/// function row. Empty for [`Why::Unsaid`].
pub fn said<'n>(why: &Why, body: &Body, named: &dyn Fn(FnId) -> Option<&'n str>) -> String {
    let temp = |n: Name| body.names[n.index()].source.starts_with('@');
    let code = |n: Name| code(body, n);
    let needs = |goal: &Option<std::sync::Arc<str>>| match goal {
        Some(g) => format!("it needs {g}, and "),
        None => String::new(),
    };
    match why {
        Why::Unsaid => String::new(),
        Why::Input(n) => format!("{} is read from input", code(*n)),
        Why::Callee(n, f, goal) => {
            let from = (f.and_then(named)).map_or("a call".to_string(), |r| {
                format!("`{}(..)`", body.spelled(r))
            });
            let line = body.names[n.index()].line;
            let who = match temp(*n) && goal.is_some() {
                true => "that value".to_string(),
                false => code(*n),
            };
            let states = match goal {
                Some(_) => "does not state it",
                None => "states nothing about it",
            };
            format!(
                "{}{who} is the result of {from} at line {line}, whose signature {states}",
                needs(goal)
            )
        }
        Why::Caller(n, goal, clause) => {
            let read = matches!(
                &body.names[n.index()].borrow_kind,
                Some(BorrowKind::Param { cap: "read", .. })
            );
            let fix = match clause {
                Some(c) => format!(
                    "; add `where {c}` to `{0}`, and each call checks it where the caller cannot \
                     show it",
                    body.spoken(*n)
                ),
                None if !read => {
                    "; only a `read` parameter takes a `where` clause that could state it".into()
                }
                None => String::new(),
            };
            format!(
                "it needs {goal}, and `{}` is a parameter, so the function cannot know what its \
                 callers pass{fix}",
                body.spoken(*n)
            )
        }
        Why::Resized(n) => format!("a call in the loop may resize {}", code(*n)),
        Why::Place(n) => format!(
            "{} is read from a field, an element or module state, and the compiler keeps no \
             facts about such reads",
            n.map_or("the array".into(), code)
        ),
        Why::Counter(n, goal) => format!(
            "{}the loop moves {} without a test of that; a loop condition that implies it drops \
             the check",
            needs(goal),
            code(*n)
        ),
        Why::Unproved(goal) => format!("it needs {goal}, and the compiler cannot show that here"),
        Why::Wraps(n) => {
            format!(
                "the sum {} may wrap, and the compiler keeps no fact of a sum it cannot show \
                 stays within 2^62",
                sum(*n, body)
            )
        }
        Why::Rule => "the compiler proves only `where` rules that state equal lengths".into(),
        Why::NoProof => {
            "the compiler sees why it holds, but its logic kernel has no proof of the function \
             without the check"
                .into()
        }
        Why::GaveUp => {
            "the compiler sees why it holds, but the search for a proof of this long function \
             ended at its limit; in a shorter function the check may go"
                .into()
        }
        Why::Nonlinear => {
            "the compiler proves only sums of names and lengths times constants, and this check \
             is no such sum"
                .into()
        }
    }
}

/// `n` as code; a temporary reads `the value of line N`, which is none.
fn code(body: &Body, n: Name) -> String {
    match body.names[n.index()].source.starts_with('@') {
        true => body.spoken(n).into_owned(),
        false => format!("`{}`", body.spoken(n)),
    }
}

/// The sum or difference bound to `n`, as code.
fn sum(n: Name, body: &Body) -> String {
    let sum = rows(&body.stmts).find_map(|(s, _)| match s {
        St::Let(m, Rhs::Prim(Op::Bin(op @ (BinOp::Add | BinOp::Sub)), vs, _))
            if *m == n && vs.len() == 2 =>
        {
            let side = |v: &Val| match v {
                Val::Name(v) => body.names[v.index()]
                    .path
                    .clone()
                    .unwrap_or_else(|| body.spoken(*v).into_owned()),
                Val::Lit(Lit::Int(k)) => k.to_string(),
                Val::Lit(_) => "a literal".into(),
            };
            let op = if *op == BinOp::Add { "+" } else { "-" };
            Some(format!("`{} {op} {}`", side(&vs[0]), side(&vs[1])))
        }
        _ => None,
    });
    sum.unwrap_or_else(|| code(body, n))
}

/// `text` with each temporary of `line`, `the value of line N`, as `this
/// value`: a hover stands at the expression that makes it.
fn here(text: &str, line: usize) -> String {
    let temp = format!("the value of line {line}");
    let mut out = String::new();
    let mut parts = text.split(&temp).peekable();
    while let Some(part) = parts.next() {
        out += part;
        if let Some(next) = parts.peek() {
            // `line 4` is no part of `line 44`.
            out += match next.starts_with(|c: char| c.is_ascii_digit()) {
                true => &temp,
                false => "this value",
            };
        }
    }
    out
}

/// [`said`] in one line, for a hover on the check at `line`: the goal the
/// compiler cannot show, or what hides it where the reason has no goal.
pub fn brief<'n>(
    why: &Why,
    body: &Body,
    line: usize,
    named: &dyn Fn(FnId) -> Option<&'n str>,
) -> Brief {
    let code = |n: Name| code(body, n);
    let cannot = |goal: &str| format!("Can't prove {goal}");
    let hidden = |by: String| format!("Can't prove it: {by}");
    let mut fix = None;
    let why = match why {
        Why::Unsaid => String::new(),
        Why::Callee(_, _, Some(goal)) | Why::Counter(_, Some(goal)) | Why::Unproved(goal) => {
            cannot(goal)
        }
        Why::Caller(n, goal, clause) => {
            fix = (clause.as_ref()).map(|c| format!("add `where {c}` to {}", code(*n)));
            cannot(goal)
        }
        Why::Input(n) => hidden(format!("{} comes from input", code(*n))),
        Why::Callee(n, f, None) => match f.and_then(named) {
            Some(f) => hidden(format!(
                "`{}` promises nothing about {}",
                body.spelled(f),
                code(*n)
            )),
            None => hidden(format!("nothing is known about {}", code(*n))),
        },
        Why::Counter(n, None) => hidden(format!("the loop changes {}", code(*n))),
        Why::Resized(n) => hidden(format!("{} may change size in this loop", code(*n))),
        Why::Place(Some(n)) => hidden(format!("{} is read from a field or an element", code(*n))),
        Why::Place(None) => hidden("the array is read from a field or an element".into()),
        Why::Wraps(n) => hidden(format!("{} may overflow", sum(*n, body))),
        Why::Rule => hidden("only a `where` about equal lengths can be proved".into()),
        Why::NoProof => hidden("the logic kernel has no proof of this function".into()),
        Why::GaveUp => {
            hidden("the search for a proof of this long function ended at its limit".into())
        }
        Why::Nonlinear => hidden("only sums of names and lengths can be proved".into()),
    };
    Brief {
        why: here(&why, line),
        fix,
    }
}

/// Orders `facts` by line and numbers each within its line.
fn number(facts: &mut [Fact]) {
    facts.sort_by_key(|f| f.line);
    let mut ordinal = 0;
    for i in 0..facts.len() {
        let same = i > 0 && facts[i - 1].line == facts[i].line;
        ordinal = if same { ordinal + 1 } else { 0 };
        facts[i].ordinal = ordinal;
    }
}

/// Each frame of each function the root file declares, as `(source
/// function, frame)` in function-table order: the first instance of a generic
/// function and the lambdas lifted out of it. A `test` or `bench` block is no
/// function of `program`.
pub fn root_frames<'w>(program: &Program, world: &'w World) -> Vec<(FnId, &'w Body)> {
    let rows = world.fn_rows();
    let mut holders: Vec<(FnId, FnId)> = Vec::new();
    let mut out = Vec::new();
    for i in 0..rows.len() {
        let Some(body) = world.body_at(FnId::nth(i)).filter(|b| b.file.is_none()) else {
            continue;
        };
        let Some((s, holder)) = held_by(program, world, body) else {
            continue;
        };
        if program.functions[s.index()].is_side() {
            continue;
        }
        match holders.iter().find(|h| h.0 == s) {
            Some(h) if h.1 != holder => continue,
            Some(_) => {}
            None => holders.push((s, holder)),
        }
        out.push((s, body));
    }
    out
}

/// Per function the root file declares, what the build does in it with each proved
/// theorem that fits ([`crate::join`]), by line.
pub fn theorems(program: &Program, world: &World) -> Vec<(FnId, Vec<(usize, String)>)> {
    let mut out: Vec<(FnId, Vec<(usize, String)>)> = Vec::new();
    if world.swaps.is_empty() {
        return out;
    }
    for (s, body) in root_frames(program, world) {
        let mut notes: Vec<(usize, String)> = (crate::join::uses(body, world).into_iter())
            .map(|u| (u.line, spoken_use(program, world, &u)))
            .collect();
        notes.dedup();
        match out.iter_mut().find(|(f, _)| *f == s) {
            Some((_, of)) => of.extend(notes),
            None if notes.is_empty() => {}
            None => out.push((s, notes)),
        }
    }
    out.iter_mut()
        .for_each(|(_, notes)| notes.sort_by_key(|n| n.0));
    out
}

fn spoken_use(program: &Program, world: &World, u: &crate::join::Use) -> String {
    use crate::join::Stop;
    let theorem = program
        .spellings
        .written(world.swaps[u.swap].theorem.as_str());
    let some = |n: usize, one: &str| match n {
        0 => None,
        1 => Some(format!("1{one}")),
        n => Some(format!("{n}{one}s")),
    };
    match u.did {
        Ok([loops, arrays]) => {
            let fewer = [some(loops, " loop"), some(arrays, " array")];
            let fewer: Vec<String> = fewer.into_iter().flatten().collect();
            format!(
                "the theorem `{theorem}` replaces this code: {} fewer",
                fewer.join(" and ")
            )
        }
        Err(stop) => {
            let why = match stop {
                Stop::Shows => "this code reads or writes what other code sees",
                Stop::Fails => "this code may fail",
                Stop::Endless => "this code may not end",
                Stop::Unknown => "this code calls a function not known here",
            };
            format!("the theorem `{theorem}` is not used: {why}")
        }
    }
}

/// The source function whose code `body` is, and the instance of it that `body` is or was lifted
/// out of: `f@lambda:L:C` is a lambda of `f`.
pub(crate) fn held_by(program: &Program, world: &World, body: &Body) -> Option<(FnId, FnId)> {
    let holder = world.fn_id(body.name.split("@lambda").next().unwrap_or_default())?;
    let generic = world.fn_rows()[holder.index()].generic.as_ref();
    let source = generic.map_or(holder, |g| g.0);
    (source.index() < program.functions.len()).then_some((source, holder))
}

/// The function whose declaration holds the code of `id`: a default is written
/// in the function it belongs to ([`vyrn_frontend::ast::short_name`]).
pub fn declared(program: &Program, id: FnId) -> FnId {
    let named = |full| program.functions.iter().position(|f| f.name == full);
    vyrn_frontend::ast::full_name(&program.functions[id.index()].name)
        .and_then(named)
        .map_or(id, FnId::nth)
}

/// The arrays each call of the root file copies to a device ([`Kind::Sends`]), with the source
/// function: of every instance, because the device may be a type parameter.
fn sends(program: &Program, world: &World) -> Vec<(FnId, Fact)> {
    let rows = world.fn_rows();
    let sends = crate::sends::Sends::of(world);
    let mut out = Vec::new();
    if sends.is_empty() {
        return out;
    }
    for i in 0..rows.len() {
        let Some(body) = world.body_at(FnId::nth(i)).filter(|b| b.file.is_none()) else {
            continue;
        };
        let Some((source, _)) = held_by(program, world, body) else {
            continue;
        };
        for (s, depth) in vyrn_frontend::core::rows(&body.stmts) {
            let line = match s {
                St::Let(n, _) => body.names[n.index()].line,
                St::Do { line, .. } => *line,
                _ => continue,
            };
            for n in sends.copied(world, body, s) {
                let fact = Fact {
                    line: line as u32,
                    ordinal: 0,
                    depth,
                    span: s.span(&body.names),
                    kind: Kind::Sends(body.spoken(n).to_string()),
                };
                out.push((source, fact));
            }
        }
    }
    out
}

/// The facts of each function the root file declares ([`root_frames`]), as
/// `(source function, facts)`, a lifted lambda and a default counted with
/// their function. A
/// function with no fact is left out.
pub fn root(program: &Program, world: &World) -> Vec<(FnId, Vec<Fact>)> {
    let erased = crate::verdict::erased(program, world);
    let mut out: Vec<(FnId, Vec<Fact>)> = Vec::new();
    for (s, body) in root_frames(program, world) {
        let facts = facts(program, body, world, &erased);
        let s = declared(program, s);
        match out.iter_mut().find(|r| r.0 == s) {
            Some(r) => r.1.extend(facts),
            None => out.push((s, facts)),
        }
    }
    for (s, fact) in sends(program, world) {
        let s = declared(program, s);
        match out.iter_mut().find(|r| r.0 == s) {
            // Each instance of a generic function runs on a device of its own.
            Some(r) if r.1.contains(&fact) => {}
            Some(r) => r.1.push(fact),
            None => out.push((s, vec![fact])),
        }
    }
    out.into_iter()
        .map(|(id, mut facts)| {
            number(&mut facts);
            (id, facts)
        })
        .filter(|(_, facts)| !facts.is_empty())
        .collect()
}

/// The `vyrn why --proofs` lines of the removed checks `proofs` of `body`, in
/// source order: per goal, its line, the check and the goal, then each
/// premise with its source, indented by its depth in the tree.
pub fn proof_lines(program: &Program, world: &World, body: &Body, proofs: &[Proof]) -> Vec<String> {
    let mut sorted: Vec<&Proof> = proofs.iter().collect();
    sorted.sort_by_key(|p| (p.site.line, p.site.ordinal));
    let mut out = Vec::new();
    for p in sorted {
        let what = guarded(&p.guard, p.rule);
        let goal = p.goal.as_deref().unwrap_or("no path reaches it");
        out.push(format!("{:>5}  {what} check: {goal}", p.site.line));
        for l in &p.tree {
            let pad = " ".repeat(9 + 2 * l.depth as usize);
            let src = match l.again {
                true => "(above)".to_string(),
                false => source(program, world, body, l.src),
            };
            out.push(format!("{pad}{:<24} {src}", l.fact));
        }
    }
    out
}

/// The proof of each check the compiler removes in the root file. It
/// walks every root body once more with tags on, so the editor asks for it
/// only on a hover, never on an edit.
pub fn root_proofs(program: &Program, world: &World) -> Vec<CheckProof> {
    let mut out = Vec::new();
    for (_, body) in root_frames(program, world) {
        for p in body.id.map(|f| world.proofs(f)).unwrap_or_default() {
            let grounds = (p.tree.iter())
                .filter(|l| l.named && !l.again)
                .filter_map(|l| {
                    let (words, line) = ground(program, world, body, l.src)?;
                    Some(Ground {
                        fact: match l.src.kind {
                            Premise::Logic => String::new(),
                            _ => l.fact.clone(),
                        },
                        words,
                        line,
                    })
                });
            out.push(CheckProof {
                line: p.site.line,
                span: p.span,
                reached: p.goal.is_some(),
                grounds: grounds.collect(),
                text: proof_lines(program, world, body, std::slice::from_ref(&p)).join("\n"),
            });
        }
    }
    out
}

/// What makes a fact of source `src` true, for a hover, and the line that
/// says it: `None` for a step the prover derives from other facts, and for an
/// axiom, which holds of every program.
fn ground(
    program: &Program,
    world: &World,
    body: &Body,
    src: Src,
) -> Option<(String, Option<usize>)> {
    let code = |n: Name| format!("`{}`", body.spoken(n));
    let callee = |f: Option<FnId>| match f.and_then(|f| world.fn_rows().get(f.index())) {
        Some(r) => format!("`{}`", program.spellings.written(&r.name)),
        None => "the function called".into(),
    };
    let (words, at) = match src.kind {
        Premise::Clause(p) => (format!("the `where` on {}", code(p)), false),
        Premise::Ensures(f) | Premise::Summary(f) => (format!("what {} returns,", callee(f)), true),
        Premise::Test(_) => (String::new(), true),
        Premise::Passed => ("checked on".into(), true),
        Premise::Invariant => ("always true in this loop".into(), false),
        Premise::Declared => ("stated by the loop on".into(), true),
        // A later line may change the name, so the fact is true from that line and not of now.
        Premise::Let(_) | Premise::Store => ("after".into(), true),
        Premise::Type(n) => (format!("the type of {}", code(n)), false),
        Premise::Builtin => ("follows from".into(), true),
        Premise::Element(a) => (format!("true of every element of {}", code(a)), false),
        Premise::Entry => ("true at every call of this function".into(), false),
        Premise::Record(r) => (format!("always true of {}", code(r)), false),
        Premise::Logic => ("proved from the whole function".into(), false),
        Premise::Axiom
        | Premise::Join
        | Premise::Sum(_)
        | Premise::Raised
        | Premise::Moved
        | Premise::Untraced => return None,
    };
    Some((words, at.then_some(src.line as usize)))
}

/// Where a premise comes from, over the names the body's source spells.
pub fn source(program: &Program, world: &World, body: &Body, src: Src) -> String {
    let at = src.line;
    let code = |n: Name| format!("`{}`", body.spoken(n));
    let callee = |f: Option<FnId>| match f.and_then(|f| world.fn_rows().get(f.index())) {
        Some(r) => format!("`{}`", program.spellings.written(&r.name)),
        None => "the callee".into(),
    };
    match src.kind {
        Premise::Clause(p) => format!("parameter clause of {}", code(p)),
        Premise::Ensures(f) => format!("result clause of {}, at the call on line {at}", callee(f)),
        Premise::Test(true) => format!("test on line {at}, true"),
        Premise::Test(false) => format!("test on line {at}, false"),
        Premise::Passed => format!("a check that stays, line {at}"),
        Premise::Invariant => "invariant the loop head inferred".into(),
        Premise::Declared => format!("invariant of the loop on line {at}"),
        Premise::Let(n) => format!("let {}, line {at}", code(n)),
        Premise::Type(n) => format!("the type of {}", code(n)),
        Premise::Builtin => format!("what the builtin states, line {at}"),
        Premise::Store => format!("the store on line {at}"),
        Premise::Element(a) => format!("an element bound of {}, line {at}", code(a)),
        Premise::Axiom => "length axiom".into(),
        Premise::Entry => "inferred: an entry fact every caller proves".into(),
        Premise::Summary(f) => {
            format!(
                "inferred: the summary of {}, at the call on line {at}",
                callee(f)
            )
        }
        Premise::Record(r) => format!("inferred: a record fact of {}", code(r)),
        Premise::Join => "on every path into this row".into(),
        Premise::Sum(n) => format!("a sum that eliminated {}", code(n)),
        Premise::Raised => "a bound a disequality raised".into(),
        Premise::Moved => "moved by a length change".into(),
        Premise::Logic => "the body's proof, which the logic kernel checks".into(),
        Premise::Untraced => "untraced".into(),
    }
}

/// One printed row of `why --cost`: what one verb does on one line of a function.
#[derive(Debug, Clone, Default)]
pub struct CostRow {
    /// The deepest loop nest among the line's facts of this verb.
    pub depth: u32,
    whats: Vec<What>,
}

/// What a row does: the noun (a type, a callee, a check's kind), the reason, and the span of
/// each time the line states the pair.
#[derive(Debug, Clone)]
struct What {
    noun: String,
    why: String,
    brief: Brief,
    at: Vec<Span>,
}

impl CostRow {
    /// Each noun once as `say` spells it, with the count of its sites under every reason:
    /// `String x3`.
    fn nouns(&self, say: impl Fn(&str) -> String) -> Vec<String> {
        let mut counted: Vec<(&str, usize)> = Vec::new();
        for What { noun, at, .. } in &self.whats {
            match counted.iter_mut().find(|c| c.0 == noun) {
                Some(c) => c.1 += at.len(),
                None => counted.push((noun, at.len())),
            }
        }
        (counted.into_iter())
            .map(|(noun, n)| match n {
                1 => say(noun),
                n => format!("{} x{n}", say(noun)),
            })
            .collect()
    }

    /// The row in a few plain words, for an inlay label: `allocates Folded`,
    /// `index checked`, `push may allocate`.
    pub fn label(&self, verb: Verb) -> String {
        let nouns = self.nouns(str::to_string).join(", ");
        match verb {
            Verb::Copies => format!("copies {nouns}"),
            Verb::Allocates => format!("allocates {nouns}"),
            Verb::Enters => format!("{nouns} allocates"),
            Verb::Grows => format!("{nouns} may allocate"),
            Verb::Keeps => format!("{nouns} checked"),
            Verb::Refuses => format!("{nouns} check refused"),
            Verb::Stays => format!("{nouns} call kept"),
            Verb::Proves => format!("{nouns} proved"),
            Verb::Erases => format!("{nouns} erased"),
            Verb::Backtracks => format!("{nouns} backtracks"),
            Verb::Several => format!("{nouns} takes several instructions"),
            Verb::Unstated => format!("{nouns} clause not stated"),
            Verb::Sends => format!("copies {nouns} to the device"),
        }
    }

    /// Each noun of the row with its count and reason, code in backticks: `` `String` x2 ``,
    /// `` `push(..)` ``, `index check: the reason`.
    pub fn items(&self, verb: Verb) -> Vec<String> {
        (self.cost_items(verb).iter())
            .map(|i| i.text(i.spans.len()))
            .collect()
    }

    /// Each noun of the row in the verb's words, its reason after the verb's separator, and
    /// its spans, so an editor can word an item for some of its sites.
    pub fn cost_items(&self, verb: Verb) -> Vec<CostItem> {
        let (say, sep): (fn(&str) -> String, &str) = match verb {
            Verb::Copies => (|n| format!("`{n}`"), ": "),
            Verb::Allocates => (|n| format!("`{n}`"), ": "),
            Verb::Enters => (|n| format!("`{n}(..)`"), " from "),
            Verb::Grows => (|n| format!("`{n}(..)`"), ""),
            Verb::Keeps => (|n| format!("{n} check"), ": "),
            Verb::Refuses => (|n| format!("{n} check refused"), ": "),
            Verb::Stays => (|n| format!("`{n}(..)`"), ", because "),
            Verb::Proves => (|n| format!("{n} check proved"), ""),
            Verb::Erases => (|n| format!("`{n}(..)` erased"), ""),
            Verb::Backtracks => (|n| format!("`{n}` backtracks"), ": "),
            Verb::Several => (|n| format!("`{n}` takes several instructions"), ": "),
            Verb::Unstated => (|n| format!("`{n}(..)` states no clause"), ": "),
            // A value with no name is words: `the value of line 3`.
            Verb::Sends => (
                |n| match n.contains(' ') {
                    true => n.to_string(),
                    false => format!("`{n}`"),
                },
                "",
            ),
        };
        (self.whats.iter())
            .map(
                |What {
                     noun,
                     why,
                     brief,
                     at,
                 }| CostItem {
                    brief: self.brief(verb, &say(noun), why, &brief.why),
                    fix: match verb == Verb::Grows && self.depth > 0 {
                        true => Some("`reserve` the room before the loop".into()),
                        false => brief.fix.clone(),
                    },
                    noun: say(noun),
                    reason: match why.is_empty() {
                        true => String::new(),
                        false => format!("{sep}{why}"),
                    },
                    spans: at.clone(),
                },
            )
            .collect()
    }

    /// A noun of the row as a hover's line under the title of `verb`, with its reason `why`.
    /// `short` is a kept check's reason in one line.
    fn brief(&self, verb: Verb, noun: &str, why: &str, short: &str) -> String {
        match verb {
            Verb::Proves => String::new(),
            Verb::Keeps | Verb::Refuses if !short.is_empty() => short.to_string(),
            Verb::Enters if why.starts_with("generated by") => format!("{noun}, {why}"),
            Verb::Enters => format!("{noun} from {why}"),
            Verb::Backtracks => "this pattern's time can grow exponentially".into(),
            _ if why.is_empty() => noun.to_string(),
            _ => format!("{noun}: {why}"),
        }
    }

    /// How many facts the row joins.
    pub fn count(&self) -> usize {
        self.whats.iter().map(|w| w.at.len()).sum()
    }

    /// The row in full, with code in backticks: what it does and why, for `why --cost`
    /// and a hover.
    pub fn text(&self, verb: Verb) -> String {
        let items = self.items(verb);
        match verb {
            Verb::Copies => format!("copies {}", items.join("; ")),
            Verb::Allocates => format!("allocates {}", items.join(", ")),
            Verb::Enters => format!("allocates in {}", items.join(", ")),
            Verb::Grows => format!(
                "{} may allocate when it outgrows its capacity",
                items.join(", ")
            ),
            Verb::Keeps | Verb::Refuses => items.join("; "),
            Verb::Stays => format!("call kept: {}", items.join("; ")),
            Verb::Proves | Verb::Erases => items.join("; "),
            Verb::Backtracks | Verb::Several | Verb::Unstated => items.join("; "),
            Verb::Sends => format!(
                "each run on a GPU copies {} there, because no device holds it",
                items.join(", ")
            ),
        }
    }
}

/// Why a `=~` that backtracks costs what it costs.
const BACKTRACKS: &str = "its pattern has a backreference, an atomic group or a possessive \
                          repeat, so its time is exponential in the worst case, and it traps \
                          past the step budget of `std/regex`";

/// The rows of one function, by line and then by verb.
pub type CostFn = (FnId, BTreeMap<(u32, Verb), CostRow>);

/// The rows of each function and the summary counts: `(rows, rows in loops)` of allocating,
/// growing, copying, kept and proved.
pub type CostTable = (Vec<CostFn>, [(usize, usize); 5]);

/// The rows of `why --cost` for each function of the root file ([`root`]), in function-table
/// order, with the editor's proof rows where `proofs` holds ([`Verb::proves`]). `named`
/// spells the file a call enters.
pub fn table(
    program: &Program,
    world: &World,
    named: &dyn Fn(&str) -> String,
    proofs: bool,
) -> CostTable {
    let mut tally = [(0usize, 0usize); 5];
    let mut out = Vec::new();
    for (id, facts) in root(program, world) {
        let mut shown: BTreeMap<(u32, Verb), CostRow> = BTreeMap::new();
        for f in &facts {
            let (slot, what) = match &f.kind {
                Kind::Copy { ty, why } => (Some(2), (ty.clone(), why.to_string())),
                Kind::Alloc(w, why) => (Some(0), (w.clone(), why.to_string())),
                Kind::Enters(c, from) => (Some(0), (c.clone(), named(from))),
                Kind::Grows(b) => (Some(1), (b.clone(), String::new())),
                Kind::Check {
                    what, kept, why, ..
                } => (
                    Some(3 + usize::from(!kept)),
                    (what.to_string(), why.clone()),
                ),
                Kind::Stays(c, why) => (None, (c.clone(), why.clone())),
                Kind::Erased(c) => (None, (c.clone(), String::new())),
                Kind::Backtracks => (None, ("=~".to_string(), BACKTRACKS.to_string())),
                Kind::Several(op, why) => (None, (op.clone(), why.to_string())),
                Kind::Unstated(c, why) => (None, (c.clone(), why.clone())),
                Kind::Sends(name) => (None, (name.clone(), String::new())),
            };
            if let Some(slot) = slot {
                tally[slot].0 += 1;
                tally[slot].1 += usize::from(f.depth > 0);
            }
            let Some(verb) = f.kind.verb().filter(|v| proofs || !v.proves()) else {
                continue;
            };
            let row = shown.entry((f.line, verb)).or_default();
            row.depth = row.depth.max(f.depth);
            match (row.whats.iter_mut()).find(|w| (&w.noun, &w.why) == (&what.0, &what.1)) {
                Some(w) => w.at.push(f.span),
                None => row.whats.push(What {
                    noun: what.0,
                    why: what.1,
                    brief: match &f.kind {
                        Kind::Check { brief, .. } => brief.clone(),
                        _ => Brief::default(),
                    },
                    at: vec![f.span],
                }),
            }
        }
        out.push((id, shown));
    }
    (out, tally)
}

/// [`table`] for the editor: each function's rows in the frontend's shape. A call into another
/// file is named by the file's last path segment, `std/strings` by its import.
pub fn fn_costs(program: &Program, world: &World) -> Vec<FnCost> {
    let std = vyrn_frontend::manifest::std_root();
    let named = |file: &str| match std.as_deref().and_then(|s| file.strip_prefix(s)) {
        Some(m) => format!("std{}", m.trim_end_matches(".vyrn")),
        None => file.rsplit('/').next().unwrap_or(file).to_string(),
    };
    let (rows, _) = table(program, world, &named, true);
    let lines = |shown: BTreeMap<(u32, Verb), CostRow>| {
        (shown.into_iter())
            .map(|((line, verb), row)| CostLine {
                line: line as usize,
                verb: verb.word(),
                blocks: verb.blocks(),
                depth: row.depth,
                label: row.label(verb),
                text: row.text(verb),
                items: row.cost_items(verb),
                count: row.count(),
            })
            .collect()
    };
    (rows.into_iter())
        .filter(|(_, shown)| !shown.is_empty())
        .map(|(id, shown)| {
            let f = &program.functions[id.index()];
            FnCost {
                name: f.name.to_string(),
                line: f.line,
                lines: lines(shown),
            }
        })
        .collect()
}

/// A note on each function of the root file with checks that stay because the search for a proof
/// ended at its limit ([`Why::GaveUp`]), which a build alone finds.
pub fn given_up(program: &Program, world: &World) -> Vec<FnNote> {
    fn lines(b: &Body, out: &mut Vec<u32>) {
        out.extend(rows(&b.stmts).filter_map(|(s, _)| match s {
            St::Check(c) if c.why == Why::GaveUp => Some(c.site.line as u32),
            _ => None,
        }));
        b.lambdas.iter().for_each(|l| lines(l, out));
    }
    (crate::verdict::table(program, world).into_iter())
        .filter_map(|v| {
            let mut at = Vec::new();
            lines(world.body_at(v.id)?, &mut at);
            let n = at.len();
            at.sort_unstable();
            at.dedup();
            let (from, to) = (*at.first()?, *at.last()?);
            let (checks, stay, hold) = match n {
                1 => ("check", "stays", "it holds"),
                _ => ("checks", "stay", "they hold"),
            };
            let place = match at.len() {
                1 => format!("on line {from}"),
                _ => format!("between lines {from} and {to}"),
            };
            let f = &program.functions[v.id.index()];
            Some(FnNote {
                name: program.spellings.speech(None).name(&f.name),
                file: None,
                line: f.line,
                title: format!("{n} {checks} {stay}"),
                why: format!(
                    "{n} {checks} {place} {stay}, though the compiler sees why {hold}: the \
                     search for a proof of this long function ended at its limit. In a shorter \
                     function {} may go.",
                    if n == 1 { "it" } else { "they" }
                ),
            })
        })
        .collect()
}

/// The inferred contracts of the root file's functions and record types
/// ([`World::contract_notes`], [`World::invariant_notes`]), each as the lens above it.
pub fn contract_notes(program: &Program, world: &World) -> Vec<ContractNote> {
    let fns = (crate::verdict::table(program, world).into_iter()).flat_map(|v| {
        let f = &program.functions[v.id.index()];
        (world.contract_notes(v.id).into_iter())
            .filter_map(|n| n.lens())
            .map(move |text| ContractNote {
                name: f.name.to_string(),
                line: Some(f.line),
                text,
            })
    });
    let types = (program.type_decls.iter())
        .filter(|d| d.module.is_none())
        .flat_map(|d| {
            (world.invariant_notes(&d.name).into_iter())
                .filter_map(|n| n.lens())
                .map(|text| ContractNote {
                    name: d.name.clone(),
                    line: None,
                    text,
                })
        });
    fns.chain(types).collect()
}

/// What the row costs, if anything. A copy, a growing builtin and a call
/// into another file's allocating function come before the allocation test,
/// because each of them is also a row that binds an owned result.
fn row_kind(
    rhs: &Rhs,
    names: &[NameInfo],
    bound: Option<Name>,
    world: &World,
    frame: &Body,
) -> Option<Kind> {
    if crate::verdict::backtracks(rhs) {
        return Some(Kind::Backtracks);
    }
    if let Some((op, why)) = several(rhs, names) {
        return Some(Kind::Several(op, why));
    }
    let sp = frame.speech();
    let ty = |made: Made<'_>| match bound {
        Some(n)
            if !matches!(
                made,
                Made::Prim(Op::Closure(_)) | Made::Make(Ctor::Closure(_))
            ) =>
        {
            sp.ty(&names[n.index()].ty).to_string()
        }
        _ => words(made),
    };
    if let Some(what) = rhs.copies(names) {
        let why = match what {
            Copied::Render => "copied into the template",
            Copied::Value if bound.is_some_and(|n| names[n.index()].implicit_copy) => {
                "the value is borrowed, and its new holder must own it"
            }
            Copied::Value => "",
        };
        let copied = match (what, bound) {
            (Copied::Render, _) => "String".to_string(),
            (Copied::Value, Some(n)) => sp.ty(&names[n.index()].ty).to_string(),
            (Copied::Value, None) => "value".to_string(),
        };
        return Some(Kind::Copy { ty: copied, why });
    }
    if let Rhs::Call { callee, kind, .. } = rhs {
        if grows(callee) {
            return Some(Kind::Grows(callee.trim_start_matches('@').to_string()));
        }
        if let Callee::Fn(id) = kind {
            let from = world.allocating_file(*id)?;
            return Some(Kind::Enters(
                frame.spelled(callee).to_string(),
                from.to_string(),
            ));
        }
        // A user body states its own allocations.
        if kind.declared() || kind.value().is_some() {
            return None;
        }
    }
    rhs.allocates(names, bound)
        .map(|m| Kind::Alloc(ty(m), made_why(m)))
}

/// The vector operation `rhs` is, where it takes several instructions, and why.
fn several(rhs: &Rhs, names: &[NameInfo]) -> Option<(String, &'static str)> {
    use vyrn_frontend::vector;
    let on = |v: Option<&Val>| match v {
        Some(Val::Name(n)) => Some(vector::of(&names[n.index()].ty)?.0.clone()),
        _ => None,
    };
    match rhs {
        Rhs::Prim(Op::Bin(op), vs, _) => {
            let text = vyrn_frontend::parser::binop_text(*op);
            Some((
                text.to_string(),
                vector::several(text, &on(vs.first())?, true)?,
            ))
        }
        Rhs::Call { callee, args, .. } => {
            let val = |i: usize| match args.get(i) {
                Some((vyrn_frontend::core::Arg::Val(v), _)) => Some(v),
                _ => None,
            };
            let lane = on(val(0))?;
            let op = vector::op(callee).unwrap_or(callee.trim_start_matches('@'));
            let why = vector::several(op, &lane, matches!(val(1), Some(Val::Lit(_))))?;
            Some((op.to_string(), why))
        }
        _ => None,
    }
}

/// Why `made` allocates, in a few words, where its noun does not say it.
fn made_why(made: Made<'_>) -> &'static str {
    use vyrn_frontend::ast::BinOp;
    match made {
        Made::Call("@concat") | Made::Prim(Op::Bin(BinOp::Add)) => "joining Strings",
        Made::Call("@str") => "rendering a value as text",
        _ => "",
    }
}

/// Whether `callee` rebuilds its receiver and may reallocate it: `push`,
/// `reserve`, `tally`, `@strAppend`. `clear` rebuilds and keeps the buffer.
fn grows(callee: &str) -> bool {
    use vyrn_frontend::prelude::{builtin, ShapeMap, Spec};
    callee == crate::core::APPEND
        || builtin(callee)
            .is_some_and(|b| b.spec == Some(Spec::Rebuilds) && b.shape() != ShapeMap::Empties)
}

/// What a row makes when no name binds it, in the words the report uses.
fn words(made: Made<'_>) -> String {
    use vyrn_frontend::ast::BinOp;
    match made {
        Made::Prim(Op::Bin(BinOp::Add)) | Made::Call("@str" | "@concat") => "String".to_string(),
        Made::Prim(Op::Closure(_)) | Made::Make(Ctor::Closure(_)) => "closure".to_string(),
        Made::Prim(_) => "value".to_string(),
        Made::Make(Ctor::Record(t, _) | Ctor::Try(t)) => t.to_string(),
        Made::Make(Ctor::Array) => "Array".to_string(),
        Made::Make(Ctor::Map) => "Map".to_string(),
        Made::Call(c) => format!("{}(..)", c.trim_start_matches('@')),
    }
}
