//! A checked function as data: what `translated` and the loops of `laneTurns` hand to a library's
//! translator, as `std/generator/checked-code` declares it. No word of a machine or of a target stands here.
//!
//! The entry is a function the program hands over, or the turns of a `parallel` loop. Each value
//! is the one `direct` computes, bit for bit. A check is a comparison and a [`Step::Fail`]: the
//! program then runs the function itself, and the first check that fails prints what it prints
//! there.

use std::borrow::Cow;
use vyrn_frontend::hash::QuickMap;

use vyrn_frontend::ast::{
    BinOp, Capability, EnumVariant, Expr, FnId, Function, Id, Program, Type, TypeDecl, UnOp,
};
use vyrn_frontend::core::check::{Atom, Check, Guard, Raises, Side};
use vyrn_frontend::core::{
    Arg, Arm, Body, Callee, Ctor, Lanes, Lit, Name, Op, Place, Rhs, St, Target, Test, Val,
};
use vyrn_frontend::diagnostics::Diagnostic;
use vyrn_frontend::gen::Untranslated;
use vyrn_frontend::layout;
use vyrn_frontend::loader;
use vyrn_frontend::prelude::{Away, Spec};
use vyrn_frontend::schema_reflect;
use vyrn_frontend::validate;
use vyrn_lower::verdict::{self, Erased};
use vyrn_lower::{lanes, World};

use crate::direct::Num;

/// What a value is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Int(Num),
    Float32,
    Bool,
    /// So many of one kind, which a fixed array holds.
    Many(Item, u32),
}

/// What one number of a [`Kind::Many`] is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Item {
    Int(Num),
    Float32,
    Bool,
}

impl Kind {
    /// So many of it. A fixed array of fixed arrays is one row of numbers.
    fn many(self, n: u32) -> Kind {
        match self {
            Kind::Int(k) => Kind::Many(Item::Int(k), n),
            Kind::Float32 => Kind::Many(Item::Float32, n),
            Kind::Bool => Kind::Many(Item::Bool, n),
            Kind::Many(k, m) => Kind::Many(k, n * m),
        }
    }

    /// The kind of one number of it, and how many it holds where it is a [`Kind::Many`].
    fn one(self) -> (Kind, Option<u32>) {
        match self {
            Kind::Many(Item::Int(n), many) => (Kind::Int(n), Some(many)),
            Kind::Many(Item::Float32, many) => (Kind::Float32, Some(many)),
            Kind::Many(Item::Bool, many) => (Kind::Bool, Some(many)),
            one => (one, None),
        }
    }
}

/// `Int64`, which counts elements and turns.
const PLAIN: Kind = Kind::Int(Num::PLAIN);

/// The bits of a `Float32`.
const BITS: Kind = Kind::Int(Num {
    bits: 32,
    signed: false,
});

/// A number an element of an array holds: the fields to it, and its bytes from the element's
/// first.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    path: Vec<String>,
    kind: Kind,
    at: u32,
}

/// An element of an array: its parts, one where it is no record, and the bytes it takes.
#[derive(Debug, Clone, PartialEq)]
pub struct Element {
    parts: Vec<Part>,
    size: u32,
}

/// A parameter of a function.
#[derive(Debug, Clone, PartialEq)]
pub enum Param {
    Value(usize),
    Place(usize),
    Array { element: Element, written: bool },
}

/// An operation on one value.
#[derive(Debug, Clone, Copy)]
pub enum Alone {
    Negate,
    Not,
    Leading,
    Trailing,
    Ones,
    Root,
}

/// What a row does; `std/generator/checked-code` says what each means.
#[derive(Debug, Clone)]
pub enum Step {
    Const(usize, i64),
    Unary(Alone, usize, usize),
    Binary(BinOp, usize, usize, usize),
    Convert(usize, usize),
    Bits(usize, usize),
    Length(usize, usize),
    /// The array, the element and its part.
    Load(usize, usize, usize, usize),
    Store(usize, usize, usize, usize),
    Join(BinOp, usize, usize, usize),
    Set(usize, usize),
    /// Makes a value number `.2` of a [`Kind::Many`].
    Nth(usize, usize, usize),
    /// Sets number `.1` of one.
    SetNth(usize, usize, usize),
    Call(usize, Vec<usize>, Vec<usize>),
    /// Calls `.0` with `.2` and then each number below the value `.1`, in any order.
    ParallelCall(usize, usize, Vec<usize>),
    If(usize, Vec<Row>, Vec<Row>),
    Loop(Vec<Row>),
    Break,
    Continue,
    Return(Vec<usize>),
    Fail(Says),
}

/// What a failed check prints: a text, and maybe a number in it and the text after that.
#[derive(Debug, Clone)]
pub struct Says {
    text: String,
    number: Option<usize>,
    rest: String,
}

impl Says {
    fn new(text: impl Into<String>) -> Says {
        Says {
            text: text.into(),
            number: None,
            rest: String::new(),
        }
    }
}

/// A step and its source line.
#[derive(Debug, Clone)]
pub struct Row {
    pub line: usize,
    pub does: Step,
}

/// One function: `values` holds each value's kind and whether one row makes it.
#[derive(Debug, Clone, Default)]
pub struct Func {
    pub name: String,
    pub file: Option<String>,
    pub results: Vec<Kind>,
    pub params: Vec<Param>,
    /// The arrays of its own, which its [`Step::ParallelCall`] share, and how many elements each has.
    shared: Vec<(Element, u32)>,
    pub values: Vec<(Kind, bool)>,
    pub rows: Vec<Row>,
}

/// The entry, at 0, and the functions it reaches.
#[derive(Debug, Clone)]
pub struct Code {
    pub fns: Vec<Func>,
    /// How an array holds what the entry answers; `None` where it answers nothing.
    answer: Option<Element>,
    /// The type the program passes to the translator, as `TypeNode`s ([`given`]).
    given: Expr,
    /// How a sentence names the entry.
    what: String,
}

/// The `TypeNode`s of the type `ty` a program passes to a translator, none if it passes none.
///
/// # Errors
///
/// The refusal of a type that has no reflection.
pub fn given(ty: Option<&Type>, types: &QuickMap<String, TypeDecl>) -> Result<Expr, String> {
    let Some(ty) = ty else {
        return Ok(list([].into_iter()));
    };
    schema_reflect::type_nodes_lit(ty, types)
        .ok_or_else(|| format!("a translator cannot read the type `{ty}`"))
}

/// A value the program holds and a kernel of a loop takes.
pub struct Capture {
    /// The parameter of the loop's body, and the fields from it to this one.
    pub param: usize,
    pub path: Vec<String>,
    pub ty: Type,
    /// Whether it is an array, which is bound, and whether the lanes write it.
    pub array: bool,
    pub written: bool,
    /// What joins two updates of an element that several lanes may update.
    pub total: Option<BinOp>,
}

/// A parameter of a loop's body.
pub enum Given {
    /// The first turn, and the one past the last.
    First,
    End,
    /// What is at a place outside the loop.
    At(lanes::Path),
}

/// Returns the code of `target`, a function the program hands over, or a lambda whose captures
/// come before its own parameters. It answers `returns`. Each capture is a value the program holds, so its type's
/// `where` clause holds.
///
/// # Errors
///
/// The refusal of a function no data holds: what it has, and the calls that reach it.
pub fn called(
    program: &Program,
    world: &World,
    erased: &Erased,
    target: &Target,
    returns: &Type,
    given: Expr,
) -> Result<Code, String> {
    read(program, world, erased, target, returns, given, false)
}

/// [`called`]; where `helps`, for a function a run may also call from another, which proves what
/// it assumes and hands it arrays to write.
fn read(
    program: &Program,
    world: &World,
    erased: &Erased,
    target: &Target,
    returns: &Type,
    given: Expr,
    helps: bool,
) -> Result<Code, String> {
    let Some(body) = target_body(world, target) else {
        return Err("a device cannot run a function the compiler does not know at the call".into());
    };
    let body = &*body;
    let mut w = Writer::new(program, world, erased);
    w.returns.extend(body.id.map(|id| (id, returns.clone())));
    let declared =
        (body.id.and_then(|id| program.functions.get(id.index()))).filter(|f| f.name == *body.name);
    let written: Vec<bool> = (declared.iter().filter(|_| helps))
        .flat_map(|f| &f.params)
        .map(|p| p.capability == Capability::Modify)
        .collect();
    let made = match w.precondition(declared, body).filter(|_| !helps) {
        Some(why) => Err(why),
        None => w.entry(body, std::slice::from_ref(target), &written),
    };
    made.map_err(|why| w.refusal(body, &why))?;
    let what = said(body, &body.name);
    let answer = match helps && *returns == Type::Unit {
        true => None,
        false => Some(w.element_of(returns)?),
    };
    Ok(Code {
        fns: w.out,
        answer,
        given,
        what,
    })
}

/// Refuses each `where` clause of `program` about its own function that does not hold
/// ([`vyrn_lower::decide::claims`]): what a translator says where it refuses the function. Also
/// each question of that kind outside such a clause ([`vyrn_lower::decide::asked_outside`]).
///
/// # Errors
///
/// The refusals, each at its function.
pub fn settle(
    program: &Program,
    world: &World,
    translate: crate::direct::Translate<'_>,
) -> Result<(), Vec<Diagnostic>> {
    let erased = std::cell::OnceCell::new();
    let why = std::cell::RefCell::new(Vec::new());
    let ask = |f: &str, ty: Option<&Type>, with: &str| {
        let made = (|| {
            let returns = program.functions.iter().find(|g| g.name == *f);
            let returns = returns.map_or(Type::Unit, |g| g.ret.clone());
            let given = given(ty, world.ownership.proto.types())?;
            let target = Target::Fn(f.to_string());
            let erased = erased.get_or_init(|| verdict::erased(program, world));
            let code = read(program, world, erased, &target, &returns, given, true)?;
            translate(with, &code.lit()).map_err(|e| code.refused(e))
        })();
        let taken = made.is_ok();
        why.borrow_mut().extend(made.err());
        taken
    };
    let std = vyrn_frontend::manifest::std_root();
    let mut out = vyrn_lower::decide::asked_outside(program, world);
    for (f, holds) in vyrn_lower::decide::claims(program, world, &ask) {
        let said = std::mem::take(&mut *why.borrow_mut());
        let name = program.spellings.written(&f.name);
        // The refusal stands in the function's file already.
        let own = f.module.as_deref();
        let own = own.map(|m| format!("{}: ", loader::shown_key(m, std.as_deref())));
        let bare = |s: String| match own.as_deref().and_then(|own| s.strip_prefix(own)) {
            Some(rest) => rest.to_string(),
            None => s,
        };
        let said: Vec<String> = said.into_iter().map(bare).collect();
        let text = match holds {
            Some(true) => continue,
            Some(false) => format!(
                "`{name}` breaks its `where` clause: {}",
                match said.is_empty() {
                    true => "it is false".to_string(),
                    false => said.join("; "),
                }
            ),
            None => format!(
                "the `where` clause of `{name}` hands on the function itself, and no constant decides it"
            ),
        };
        let text = program.spellings.unlinked(text);
        out.push(Diagnostic::error(f.line, 0, "check", text).in_file(f.module.as_deref()));
    }
    match out.is_empty() {
        true => Ok(()),
        false => Err(out),
    }
}

/// Returns the code whose run `i` is turn `i` of the loop `body` holds alone, and what it takes:
/// its parameters are each capture, an array once, and then the turn. `given` tells the parameters
/// of `body` apart, and the turns write the arrays at `writes`: the elements of those in `totals`
/// any turn may update.
///
/// # Errors
///
/// The refusal of a loop no data holds.
#[allow(clippy::too_many_arguments)]
pub fn turns(
    program: &Program,
    world: &World,
    erased: &Erased,
    body: &Body,
    given: &[Given],
    writes: &[lanes::Path],
    totals: &[(lanes::Path, BinOp)],
    line: usize,
) -> Result<(Code, Vec<Capture>), String> {
    let mut w = Writer::new(program, world, erased);
    w.returns.extend(body.id.map(|id| (id, Type::Unit)));
    let made = w.turns(body, given, writes, totals);
    let what = format!("the `parallel` loop of line {line}");
    let captures = made.map_err(|why| w.refused(&what, body, &why))?;
    let code = Code {
        fns: w.out,
        answer: None,
        given: self::given(None, &QuickMap::default())?,
        what,
    };
    Ok((code, captures))
}

/// Whether a `where` clause of `program` is about its own function ([`settle`]).
pub fn claims(program: &Program) -> bool {
    (program.functions.iter()).any(|f| vyrn_frontend::ast::claimed(&f.name).is_some())
}

/// The refusals of [`settle`] in the file `root` that holds `text`, for an editor: its analysis
/// builds no body a translator could read, so this loads the program as a build does. None for a
/// program that does not check.
pub fn unsettled(
    text: &str,
    root: &str,
    opts: &vyrn_frontend::loader::LoadOptions,
    resolver: &dyn vyrn_frontend::loader::ModuleResolver,
    engine: &vyrn_frontend::gen::GenEngine,
) -> Vec<Diagnostic> {
    built(text, root, opts, resolver, engine, |program, world| {
        let linker = (root, opts, resolver);
        let settled = settle(program, world, &|with, code| {
            vyrn_frontend::gen::translate(program, with, code, Some(engine), Some(linker))
        });
        let mut refused = settled.err().unwrap_or_default();
        refused.retain(|d| d.file.as_deref().is_none_or(|f| f == root));
        refused
    })
    .unwrap_or_default()
}

/// Where the functions of the file `root` that holds `text`, and of each module it reaches, run
/// ([`vyrn_lower::runs_on::notes`]). For an editor, as [`unsettled`] is: empty for a program that
/// does not check. A program that reaches no translator is loaded and not checked.
pub fn places(
    text: &str,
    root: &str,
    opts: &vyrn_frontend::loader::LoadOptions,
    resolver: &dyn vyrn_frontend::loader::ModuleResolver,
    engine: &vyrn_frontend::gen::GenEngine,
) -> Vec<vyrn_frontend::symbols::FnNote> {
    let loaded = vyrn_frontend::loader::load(text, root, opts, resolver, Some(engine));
    if !loaded.is_ok_and(|p| p.intrinsics().iter().any(hands)) {
        return Vec::new();
    }
    let notes = vyrn_lower::runs_on::notes;
    built(text, root, opts, resolver, engine, notes).unwrap_or_default()
}

/// What a build of the file `root` that holds `text` keeps and proves: the costs of its functions
/// ([`vyrn_lower::insight::fn_costs`]) and a note per function whose proofs were given up
/// ([`vyrn_lower::insight::given_up`]). `None` for a program that does not check.
pub fn proved(
    text: &str,
    root: &str,
    opts: &vyrn_frontend::loader::LoadOptions,
    resolver: &dyn vyrn_frontend::loader::ModuleResolver,
    engine: &vyrn_frontend::gen::GenEngine,
) -> Option<(
    Vec<vyrn_frontend::FnCost>,
    Vec<vyrn_frontend::symbols::FnNote>,
)> {
    use vyrn_lower::insight::{fn_costs, given_up};
    let read = |p: &Program, w: &World| (fn_costs(p, w), given_up(p, w));
    built(text, root, opts, resolver, engine, read)
}

/// What `read` finds in the program at `root`, loaded as a build loads it, so with every body.
fn built<T>(
    text: &str,
    root: &str,
    opts: &vyrn_frontend::loader::LoadOptions,
    resolver: &dyn vyrn_frontend::loader::ModuleResolver,
    engine: &vyrn_frontend::gen::GenEngine,
    read: impl FnOnce(&Program, &World) -> T,
) -> Option<T> {
    vyrn_frontend::movecheck::hosted(vyrn_frontend::movecheck::Host::Emit, || {
        let loaded = vyrn_lower::load_warned(text, root, opts, resolver, Some(engine)).0;
        loaded.ok().map(|(program, world)| read(&program, &world))
    })
}

/// Whether `program` runs and may hand a function to a translator. Only the emitter knows which,
/// so a check of such a program emits it.
pub fn calls(program: &Program) -> bool {
    let runs = program.functions.iter().any(|f| f.name == *"main");
    runs && program.intrinsics().iter().any(hands)
}

/// Whether the intrinsic `f` hands a function to a translator.
fn hands(f: &Function) -> bool {
    let op = vyrn_frontend::prelude::intrinsic_op(&f.name);
    matches!(
        op.map(|o| &o.spec),
        Some(Spec::Translated | Spec::DeviceTurns)
    )
}

/// The body `target` runs, specialized over the functions it captures.
fn target_body<'w>(world: &'w World, target: &Target) -> Option<Cow<'w, Body>> {
    match target {
        Target::Fn(name) => world.emitted_of(name).map(Cow::Borrowed),
        Target::Lambda(name, _, _, fns) if fns.is_empty() => {
            world.emitted_of(name).map(Cow::Borrowed)
        }
        Target::Lambda(name, _, _, fns) => {
            let body = world.emitted_of(name)?;
            let known = |n: &Name| {
                let source = &body.names[n.index()].source;
                Some((*n, fns.iter().find(|(s, _)| s == source)?.1.clone()))
            };
            let bound: Vec<_> = body.params.iter().filter_map(known).collect();
            vyrn_lower::core::specialize(body, &bound).map(Cow::Owned)
        }
        Target::Param(..) | Target::Value(_) => None,
    }
}

/// A function being read.
struct Reading {
    of: FnId,
    /// The functions it takes.
    targets: Vec<Target>,
    name: String,
    /// `None` for the program's root file.
    file: Option<String>,
    /// The line being read.
    line: usize,
}

/// A scalar or an array a value holds, below the fields `path`. In a union it is a part of the
/// payload of one case, and `case` says which: the case and the word of the union it takes.
///
/// A fixed array holds each leaf of its element so many times, side by side: `many` has the length
/// of each fixed array the leaf is in, the outermost first, and `path` an [`EACH`] for it.
struct Leaf {
    path: Vec<String>,
    ty: Type,
    many: Vec<u32>,
    case: Option<(usize, usize)>,
}

/// The step from a fixed array to its elements in the path of a [`Leaf`].
const EACH: &str = "[]";

impl Leaf {
    /// Number `k` of it, by the path of a cell ([`verdict::cells`]).
    fn path_of(&self, mut k: u32) -> Vec<String> {
        let mut path = self.path.clone();
        let each = path.iter_mut().filter(|f| *f == EACH);
        let at: Vec<_> = (self.many.iter().rev())
            .map(|n| {
                let i = k % n;
                k /= n;
                i
            })
            .collect();
        for (f, i) in each.zip(at.into_iter().rev()) {
            *f = verdict::item(i as usize);
        }
        path
    }
}

/// The path of a [`Leaf`] that the cell at `path` is in, and the elements to it.
fn leaf_of(path: &[String]) -> (Vec<String>, Vec<usize>) {
    let at = path.iter().filter_map(|f| verdict::item_of(f)).collect();
    let path = path.iter().map(|f| match verdict::item_of(f) {
        Some(_) => EACH.to_string(),
        None => f.clone(),
    });
    (path.collect(), at)
}

/// The field of a union that payload `i` of its case `name` is.
fn payload(name: &str, i: usize) -> String {
    format!("@{name}.{i}")
}

/// What a place is.
enum Spot {
    /// What a name holds, or the elements of it that the indices lead to, each of a fixed array
    /// of so many.
    Held(Held, Vec<(Val, u32)>),
    /// The parts below a path of an element of an array.
    Element(usize, Val, Vec<Way>),
}

/// A step into an element of an array.
enum Way {
    Field(String),
    /// An element of a fixed array of so many.
    At(Val, u32),
}

/// A place whose indices are computed.
enum Site {
    /// Values of the function, or the elements of each from number `.1` of them on, as many as it
    /// has.
    Held(Vec<usize>, Option<usize>),
    /// The parts of an element of an array: each step is a field, or an element of so many.
    Element(usize, usize, Vec<Result<String, (usize, u32)>>),
}

/// What a name of a body is.
#[derive(Clone, PartialEq)]
enum Held {
    Value(usize),
    /// The array it borrows, by its number in the function.
    Array(usize),
    /// The record or union it borrows: what each of its [`Writer::leaves`] is.
    Record(Vec<(Vec<String>, Held)>),
}

impl Held {
    /// What the field `f` of it is; `None` where it has none.
    fn field(&self, f: &str) -> Option<Held> {
        let Held::Record(leaves) = self else {
            return None;
        };
        let inside: Vec<_> = (leaves.iter())
            .filter(|(path, _)| path.first().is_some_and(|p| p == f))
            .map(|(path, held)| (path[1..].to_vec(), held.clone()))
            .collect();
        (!inside.is_empty()).then(|| Held::of(inside))
    }

    /// What `leaves` are together.
    fn of(leaves: Vec<(Vec<String>, Held)>) -> Held {
        match leaves.as_slice() {
            [(path, held)] if path.is_empty() => held.clone(),
            _ => Held::Record(leaves),
        }
    }

    /// The values it is; `None` where an array is among them.
    fn values(&self) -> Option<Vec<usize>> {
        match self {
            Held::Value(v) => Some(vec![*v]),
            Held::Array(_) => None,
            Held::Record(leaves) => {
                let inside = leaves.iter().map(|(_, held)| held.values());
                Some(inside.collect::<Option<Vec<_>>>()?.concat())
            }
        }
    }
}

/// An array parameter: its element, whether a run stores into it, and how runs join a value to an
/// element any of them may update.
#[derive(Clone, PartialEq)]
struct Array {
    element: Element,
    written: bool,
    total: Option<BinOp>,
}

/// A function of the code: its row, the functions it takes, what its array parameters are, which
/// parameters it modifies and whether its loops may share turns.
type Made = (FnId, Vec<Target>, Vec<Array>, Vec<bool>, bool);

struct Writer<'p> {
    program: &'p Program,
    world: &'p World,
    erased: &'p Erased,
    /// The result of each lambda, which no declaration states.
    returns: QuickMap<FnId, Type>,
    /// The functions being read, the outermost first.
    path: Vec<Reading>,
    made: Vec<(Made, usize)>,
    out: Vec<Func>,
}

/// How a sentence names the function `name`, which `body` spells.
fn said(body: &Body, name: &str) -> String {
    match name.rsplit_once("@lambda:") {
        Some((_, at)) => format!("the lambda of line {}", at.split(':').next().unwrap_or(at)),
        None => format!("`{}`", body.speech().name(name)),
    }
}

impl<'p> Writer<'p> {
    fn new(program: &'p Program, world: &'p World, erased: &'p Erased) -> Self {
        Writer {
            program,
            world,
            erased,
            returns: QuickMap::default(),
            path: Vec::new(),
            made: Vec::new(),
            out: Vec::new(),
        }
    }

    fn kind(&self, written: &Type) -> Result<Kind, String> {
        let ty = vyrn_frontend::types::resolve(written, self.world.ownership.proto.types());
        match Num::of(&ty) {
            Some(n) => Ok(Kind::Int(n)),
            None if ty == Type::Bool => Ok(Kind::Bool),
            None if ty == Type::Float32 => Ok(Kind::Float32),
            None if matches!(ty, Type::Fn(..)) => Err(format!(
                "a `{written}` it calls as a value, and a kernel calls a function known at the call"
            )),
            None => Err(format!("a `{written}`, which no kernel holds")),
        }
    }

    /// The kind of `leaf`.
    fn kind_of(&self, leaf: &Leaf) -> Result<Kind, String> {
        let one = self.kind(&leaf.ty)?;
        match leaf.many.is_empty() {
            true => Ok(one),
            false => match leaf.many.iter().try_fold(1u32, |n, m| n.checked_mul(*m)) {
                Some(0) | None => Err("a fixed array of a length no kernel holds".into()),
                Some(n) => Ok(one.many(n)),
            },
        }
    }

    /// The element type and the length of the fixed array `ty`.
    fn fixed(&self, ty: &Type) -> Option<(Type, u32)> {
        let (elem, n) = verdict::fixed(ty, self.world.ownership.proto.types())?;
        Some((elem, u32::try_from(n).ok()?))
    }

    /// The sentence that refuses `body` for `why`, met where [`Writer::path`] stands.
    fn refusal(&self, body: &Body, why: &str) -> String {
        let speech = body.speech();
        let said = |name: &str| match name.rsplit_once("@lambda:") {
            Some((_, at)) => format!("the lambda of line {}", at.split(':').next().unwrap_or(at)),
            None => format!("`{}`", speech.name(name)),
        };
        self.refused(&said(&body.name), body, why)
    }

    /// [`Writer::refusal`] of `what`, a part of `body`.
    fn refused(&self, what: &str, body: &Body, why: &str) -> String {
        let speech = body.speech();
        let said = |name: &str| match name.rsplit_once("@lambda:") {
            Some((_, at)) => format!("the lambda of line {}", at.split(':').next().unwrap_or(at)),
            None => format!("`{}`", speech.name(name)),
        };
        let std = vyrn_frontend::manifest::std_root();
        let shown = |file: &str| vyrn_frontend::loader::shown_key(file, std.as_deref());
        let mut out = format!("a device cannot run {what}: ");
        if let Some(file) = body.file.as_deref() {
            out = format!("{}: {out}", shown(file));
        }
        for (i, calls) in self.path.windows(2).enumerate() {
            let who = if i == 0 { "it" } else { "which" };
            let (at, to) = (calls[0].line, said(&calls[1].name));
            let of = match &calls[1].file {
                file if *file == calls[0].file => String::new(),
                Some(file) => format!(" of {}", shown(file)),
                None => " of the program".into(),
            };
            out += &format!("{who} calls {to}{of} at line {at}, ");
        }
        let has = match self.path.len() {
            0 | 1 => "it has",
            _ => "which has",
        };
        let line = self.path.last().map_or(0, |p| p.line);
        out += &format!("{has} {why}");
        if line > 0 {
            out += &format!(", at line {line}");
        }
        out
    }

    /// Whether `ty` is a `String`.
    fn text(&self, ty: &Type) -> bool {
        vyrn_frontend::types::resolve(ty, self.world.ownership.proto.types()).is_string()
    }

    /// The element of an array type.
    fn element(&self, ty: &Type) -> Result<Option<Element>, String> {
        let ty = vyrn_frontend::types::resolve(ty, self.world.ownership.proto.types());
        (ty.elem().filter(|_| ty.is_seq()))
            .map(|e| self.element_of(e))
            .transpose()
    }

    /// `ty` as an element of an array.
    fn element_of(&self, ty: &Type) -> Result<Element, String> {
        let types = self.world.ownership.proto.types();
        let size = layout::shape_of(ty, types).layout()?.size;
        let mut parts = Vec::new();
        self.parts(ty, &mut Vec::new(), 0, &mut parts)?;
        match parts.is_empty() {
            true => Err(format!("a `{ty}`, which holds nothing")),
            false => Ok(Element { parts, size }),
        }
    }

    /// Adds the parts of `ty`, which stands `at` bytes into an element below the fields `path`,
    /// in the order of [`verdict::cells`].
    fn parts(
        &self,
        ty: &Type,
        path: &mut Vec<String>,
        at: u32,
        out: &mut Vec<Part>,
    ) -> Result<(), String> {
        let types = self.world.ownership.proto.types();
        if let Some((elem, n)) = verdict::fixed(ty, types) {
            let apart = layout::shape_of(&elem, types).layout()?.size;
            for k in 0..n {
                path.push(verdict::item(k));
                self.parts(&elem, path, at + k as u32 * apart, out)?;
                path.pop();
            }
            return Ok(());
        }
        let Some(fields) = vyrn_frontend::types::record_fields(ty, types) else {
            // The case of a union and its words, one after another.
            let cells = verdict::cells(ty, types);
            if cells.iter().any(|(cell, _)| !cell.is_empty()) {
                out.extend((0..).zip(cells).map(|(k, (cell, _))| Part {
                    path: [&path[..], &cell].concat(),
                    kind: PLAIN,
                    at: at + 8 * k,
                }));
                return Ok(());
            }
            out.push(Part {
                path: path.clone(),
                kind: self.kind(ty)?,
                at,
            });
            return Ok(());
        };
        let offsets = layout::shape_of(ty, types).layout()?.fields;
        for ((f, _), offset) in (layout::in_layout_order(&fields, types).iter()).zip(offsets) {
            path.push(f.name.clone());
            self.parts(&f.ty, path, at + offset, out)?;
            path.pop();
        }
        Ok(())
    }

    /// The cases of the union `ty`, in the order of their numbers; `None` where it is none.
    fn cases(&self, ty: &Type) -> Option<Vec<EnumVariant>> {
        match vyrn_frontend::types::resolve(ty, self.world.ownership.proto.types()) {
            Type::Enum(cases) => Some(cases),
            _ => None,
        }
    }

    /// Each scalar and array a value of `ty` holds, in memory order. A union holds the number of
    /// its case and the payloads of every case, of which a kernel reads that one's.
    fn leaves(&self, ty: &Type) -> Vec<Leaf> {
        let types = self.world.ownership.proto.types();
        let mut out = Vec::new();
        for (path, leaf) in verdict::leaves(ty, types) {
            let below = |f: String| [&path[..], &[f]].concat();
            if let Some((elem, n)) = self.fixed(&leaf) {
                let path = below(EACH.into());
                out.extend(self.leaves(&elem).into_iter().map(|inside| Leaf {
                    path: [&path[..], &inside.path].concat(),
                    many: [&[n], &inside.many[..]].concat(),
                    ..inside
                }));
                continue;
            }
            let many = Vec::new();
            let Some(cases) = self.cases(&leaf) else {
                let (ty, case) = (leaf, None);
                out.push(Leaf {
                    path,
                    ty,
                    many,
                    case,
                });
                continue;
            };
            out.push(Leaf {
                path: below(verdict::CASE.into()),
                ty: Type::Int,
                many,
                case: None,
            });
            for (n, case) in cases.iter().enumerate() {
                let mut word = 0;
                for (i, ty) in case.payload.iter().enumerate() {
                    let words = layout::payload_words(ty, types);
                    // A payload of two words is a record of two `Int64`, and any other record has
                    // a box, which no kernel reads.
                    let held = match words {
                        2 => verdict::leaves(ty, types),
                        _ => vec![(Vec::new(), ty.clone())],
                    };
                    for (k, (inside, ty)) in held.into_iter().enumerate() {
                        if ty != Type::Unit {
                            let mut path = below(payload(&case.name, i));
                            path.extend(inside);
                            let (many, case) = (Vec::new(), Some((n, word + k)));
                            out.push(Leaf {
                                path,
                                ty,
                                many,
                                case,
                            });
                        }
                    }
                    word += words;
                }
            }
        }
        out
    }

    /// The kind of each of the leaves of `ty`.
    fn kinds(&self, ty: &Type) -> Result<Vec<Kind>, String> {
        self.leaves(ty).iter().map(|l| self.kind_of(l)).collect()
    }

    /// What `body` answers.
    fn answers(&self, body: &Body) -> Result<Type, String> {
        let id = body.id.ok_or("a frame with no row")?;
        match self.returns.get(&id) {
            Some(ty) => Ok(ty.clone()),
            None => {
                verdict::result(self.program, self.world, id).ok_or("a result with no type".into())
            }
        }
    }

    /// The values `body` answers, one for each leaf of its result, or for each cell in memory of
    /// what a `host` reads.
    fn results(&self, body: &Body, host: bool) -> Result<Vec<Kind>, String> {
        let kinds = match self.answers(body)? {
            Type::Unit => Ok(Vec::new()),
            ty if host => (self.element_of(&ty)).map(|e| e.parts.iter().map(|p| p.kind).collect()),
            ty => self.kinds(&ty),
        };
        kinds.map_err(|why| why.replacen("a ", "a result of ", 1))
    }

    /// What `body` assumes of its arguments, which a caller proves or a check row at the call
    /// holds. A host does neither, so an index the assumption proves would leave its buffer.
    fn precondition(&self, f: Option<&Function>, body: &Body) -> Option<String> {
        for (p, n) in f.iter().flat_map(|f| &f.params).zip(&body.params) {
            if p.clause.is_some() {
                let name = &p.name;
                return Some(format!(
                    "a `where` clause on `{name}`, which nothing checks for a lane"
                ));
            }
            if let Some(ty) = self.refined(&body.names[n.index()].ty) {
                let name = &p.name;
                return Some(format!(
                    "a `where` clause on `{ty}`, the type of `{name}`, which nothing checks for a \
                     lane"
                ));
            }
        }
        None
    }

    /// The type with a `where` clause that `ty` or its element is.
    fn refined<'t>(&'t self, mut ty: &'t Type) -> Option<&'t str> {
        let types = self.world.ownership.proto.types();
        while let Type::Named(n) = ty {
            let d = types.get(n.as_str())?;
            if d.predicate.is_some() {
                return Some(n.as_str());
            }
            ty = &d.base;
        }
        self.refined(ty.elem()?)
    }

    /// The entry that runs `body`.
    fn entry(&mut self, body: &Body, targets: &[Target], written: &[bool]) -> Result<(), String> {
        if written.is_empty() && self.results(body, false)?.is_empty() {
            // A record with no field holds nothing, and says so.
            let ty = body.id.and_then(|id| self.returns.get(&id));
            let why = ty
                .filter(|ty| **ty != Type::Unit)
                .and_then(|ty| self.element_of(ty).err());
            return Err(why.map_or("no result".into(), |why| {
                why.replacen("a ", "a result of ", 1)
            }));
        }
        let (mut arrays, mut host) = (Vec::new(), Vec::new());
        for (i, p) in body.params.iter().enumerate() {
            let ty = &body.names[p.index()].ty;
            let written = written.get(i) == Some(&true);
            let given = verdict::captured(ty, self.world.ownership.proto.types(), &|_| written);
            for (_, ty) in &given {
                arrays.extend(self.element(ty)?.map(|element| Array {
                    element,
                    written,
                    total: None,
                }));
            }
            host.push(given);
        }
        self.function(body, targets, &arrays, written, Some(&host), true)
            .map(drop)
    }

    /// Reads the loop `body` as [`turns`] says.
    fn turns(
        &mut self,
        body: &Body,
        given: &[Given],
        writes: &[lanes::Path],
        totals: &[(lanes::Path, BinOp)],
    ) -> Result<Vec<Capture>, String> {
        let mut captures: Vec<Capture> = Vec::new();
        let mut known: Vec<lanes::Path> = Vec::new();
        let mut entry = Func::default();
        let value = |f: &mut Func, kind, once| {
            f.values.push((kind, once));
            f.values.len() - 1
        };
        let turn = value(&mut entry, PLAIN, false);
        // What the body gets for each parameter, and what each array of its is.
        let (mut args, mut arrays, mut bound) = (Vec::new(), Vec::new(), Vec::new());
        let mut host = vec![Vec::new(); body.params.len()];
        for (param, (n, given)) in body.params.iter().zip(given).enumerate() {
            let at = match given {
                Given::First => {
                    args.push(turn);
                    host[param].push((Vec::new(), Type::Int));
                    continue;
                }
                Given::End => {
                    let (one, past) = (
                        value(&mut entry, PLAIN, true),
                        value(&mut entry, PLAIN, true),
                    );
                    let made = [
                        Step::Const(one, 1),
                        Step::Binary(BinOp::Add, past, turn, one),
                    ];
                    entry.rows.extend(made.map(|does| Row { line: 0, does }));
                    args.push(past);
                    host[param].push((Vec::new(), Type::Int));
                    continue;
                }
                Given::At(at) => at,
            };
            let info = &body.names[n.index()];
            if self.text(&info.ty) {
                continue;
            }
            let whole = |path: &[String]| {
                let mut whole = at.clone();
                whole.1.extend(path.iter().cloned());
                whole
            };
            let changes = |path: &[String]| writes.contains(&whole(path));
            let types = self.world.ownership.proto.types();
            host[param] = verdict::captured(&info.ty, types, &changes);
            for (path, ty) in host[param].clone() {
                let whole = whole(&path);
                let element = self.element(&ty).map_err(|why| {
                    format!(
                        "`{}`, an array of {}",
                        info.source,
                        why.trim_start_matches("a ")
                    )
                })?;
                let (mut written, mut total) = (false, None);
                let array = element.is_some();
                if let Some(element) = element {
                    if let Some(i) = known.iter().position(|k| *k == whole) {
                        args.push(i);
                        arrays.push(Array::clone(&bound[i]));
                        continue;
                    }
                    written = writes.contains(&whole);
                    total = totals.iter().find(|(p, _)| *p == whole).map(|t| t.1);
                    args.push(known.len());
                    known.push(whole);
                    let array = Array {
                        element: element.clone(),
                        written,
                        total,
                    };
                    bound.push(array.clone());
                    arrays.push(array);
                    entry.params.push(Param::Array { element, written });
                } else {
                    let v = value(&mut entry, self.kind(&ty)?, false);
                    args.push(v);
                    entry.params.push(Param::Value(v));
                }
                captures.push(Capture {
                    param,
                    path,
                    ty,
                    array,
                    written,
                    total,
                });
            }
        }
        entry.params.push(Param::Value(turn));
        self.out.push(entry);
        let callee = self.function(body, &[], &arrays, &[], Some(&host), true)?;
        self.out[0].rows.push(Row {
            line: 0,
            does: Step::Call(callee, Vec::new(), args),
        });
        Ok(captures)
    }

    /// The function of `body` whose array parameters are `arrays`, in order. Each parameter
    /// `modified` marks is the caller's value. A `host` gives these parts of each argument and takes
    /// the result as memory holds them. Its `parallel` loops are [`Step::ParallelCall`] where it `splits`.
    fn function(
        &mut self,
        body: &Body,
        targets: &[Target],
        arrays: &[Array],
        modified: &[bool],
        host: Option<&[Vec<(Vec<String>, Type)>]>,
        splits: bool,
    ) -> Result<usize, String> {
        let of = body.id.ok_or("a frame with no row")?;
        if (self.path.iter()).any(|p| p.of == of && p.targets == targets) {
            return Err("a call of itself".into());
        }
        let key = (
            of,
            targets.to_vec(),
            arrays.to_vec(),
            modified.to_vec(),
            splits,
        );
        if let Some((_, at)) = self.made.iter().find(|(k, _)| *k == key) {
            return Ok(*at);
        }
        self.path.push(Reading {
            of,
            targets: targets.to_vec(),
            name: body.name.to_string(),
            file: body.file.as_deref().map(str::to_string),
            line: 0,
        });
        let at = self.out.len();
        self.out.push(Func {
            name: said(body, &body.name),
            file: body.file.as_deref().map(str::to_string),
            results: self.results(body, host.is_some())?,
            ..Func::default()
        });
        self.made.push((key, at));
        let mut f = Frame {
            f: self.out[at].clone(),
            held: vec![None; body.names.len()],
            arrays: arrays.to_vec(),
            loops: Vec::new(),
            says: None,
            answers: self.answers(body)?,
            host: host.is_some(),
            splits,
            shares: if splits { shares(body)? } else { Vec::new() },
            body,
            w: self,
        };
        let mut next = 0..arrays.len();
        for (i, p) in body.params.iter().enumerate() {
            // Only a `panic` reads a text, and the program prints it.
            if f.w.text(&body.names[p.index()].ty) {
                continue;
            }
            let mut held = Vec::new();
            let whole = &body.names[p.index()].ty;
            let given: Vec<Leaf> = match host {
                Some(given) => (given[i].iter().cloned())
                    .map(|(path, ty)| Leaf {
                        path,
                        ty,
                        many: Vec::new(),
                        case: None,
                    })
                    .collect(),
                None => f.w.leaves(whole),
            };
            for leaf in given {
                let kind = f.w.kind_of(&leaf);
                let Leaf { path, ty, .. } = leaf;
                if f.w.element(&ty)?.is_some() {
                    let n = next.next().ok_or("an array parameter with no array")?;
                    let Array {
                        element, written, ..
                    } = f.arrays[n].clone();
                    f.f.params.push(Param::Array { element, written });
                    held.push((path, Held::Array(n)));
                    continue;
                }
                let v = f.value(kind?, false);
                f.f.params.push(match modified.get(i) == Some(&true) {
                    true => Param::Place(v),
                    false => Param::Value(v),
                });
                held.push((path, Held::Value(v)));
            }
            if host.is_some() {
                held = f.unpacked(held, whole)?;
            }
            let held = Held::of(held);
            if f.shares
                .iter()
                .any(|at| at.0 == *p && below(&held, &at.1).is_some_and(|h| h.values().is_some()))
            {
                return Err(
                    "an inner `parallel` loop that changes a fixed array its function takes".into(),
                );
            }
            f.held[p.index()] = Some(held);
        }
        let goes = f.stmts(&body.stmts)?;
        if goes && !f.f.results.is_empty() {
            return Err("a path returns nothing".into());
        }
        let made = f.f;
        self.out[at] = made;
        self.path.pop();
        Ok(at)
    }
}

/// One function while its rows are read. The rows of the innermost open block are `f.rows`.
struct Frame<'w, 'p, 'b> {
    w: &'w mut Writer<'p>,
    body: &'b Body,
    f: Func,
    /// What each name of the body is, once a row binds it.
    held: Vec<Option<Held>>,
    arrays: Vec<Array>,
    /// Per open loop, whether a row leaves it.
    loops: Vec<bool>,
    /// What the `panic` prints whose trap is the next row.
    says: Option<Says>,
    /// The type of its result, and whether a host takes it and gives the arguments.
    answers: Type,
    host: bool,
    /// Whether the turns of its `parallel` loops may run at once, and what they change.
    splits: bool,
    shares: Vec<lanes::Path>,
}

/// What the turns of the `parallel` loops of `body` change, but for the loops inside those.
fn shares(body: &Body) -> Result<Vec<lanes::Path>, String> {
    fn find(ss: &[St], body: &Body, out: &mut Vec<lanes::Path>) -> Result<(), String> {
        for s in ss {
            if let St::Loop { lanes: Some(l), .. } = s {
                let parts = outline(body, *l)?.parts.into_iter();
                out.extend(parts.filter(|p| p.written).map(|p| p.array));
                continue;
            }
            for l in s.lists() {
                find(l, body, out)?;
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    find(&body.stmts, body, &mut out)?;
    Ok(out)
}

/// The loop of `body` whose turns are `lanes`, alone.
fn outline(body: &Body, lanes: Lanes) -> Result<lanes::Outline, String> {
    lanes::outline(body, lanes).ok_or_else(|| {
        "an inner `parallel` loop that reads an element through a name from before it".into()
    })
}

/// What is at the fields `path` of `held`.
fn below(held: &Held, path: &[String]) -> Option<Held> {
    path.iter().try_fold(held.clone(), |h, f| h.field(f))
}

type Bin = BinOp;

/// The one value of `vs`.
fn one(vs: Vec<usize>) -> Result<usize, String> {
    match vs.as_slice() {
        [v] => Ok(*v),
        _ => Err("a record read as a scalar".into()),
    }
}

impl<'p, 'b> Frame<'_, 'p, 'b> {
    fn value(&mut self, kind: Kind, once: bool) -> usize {
        self.f.values.push((kind, once));
        self.f.values.len() - 1
    }

    fn row(&mut self, does: Step) {
        let line = self.w.path.last().map_or(0, |p| p.line);
        self.f.rows.push(Row { line, does });
    }

    /// The new value of `kind` that `does` makes.
    fn make(&mut self, kind: Kind, does: impl FnOnce(usize) -> Step) -> usize {
        let to = self.value(kind, true);
        self.row(does(to));
        to
    }

    fn number(&mut self, kind: Kind, bits: i64) -> usize {
        self.make(kind, |to| Step::Const(to, bits))
    }

    fn two(&mut self, op: Bin, kind: Kind, a: usize, b: usize) -> usize {
        // `a > b` is `b < a`, for a NaN too, so a translator has two orders to write, not four.
        let (op, a, b) = match op {
            BinOp::Gt => (BinOp::Lt, b, a),
            BinOp::GtEq => (BinOp::LtEq, b, a),
            op => (op, a, b),
        };
        self.make(kind, |to| Step::Binary(op, to, a, b))
    }

    fn both(&mut self, a: usize, b: usize) -> usize {
        self.two(BinOp::BitAnd, Kind::Bool, a, b)
    }

    fn either(&mut self, a: usize, b: usize) -> usize {
        self.two(BinOp::BitOr, Kind::Bool, a, b)
    }

    /// The rows `f` writes, as a block of their own.
    fn block<T>(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<T, String>,
    ) -> Result<(Vec<Row>, T), String> {
        let outer = std::mem::take(&mut self.f.rows);
        let made = f(self);
        let rows = std::mem::replace(&mut self.f.rows, outer);
        Ok((rows, made?))
    }

    /// What `panic(args)` prints: the message, and the site the lowering added.
    fn panics(&self, args: &[(Arg, Capability)]) -> Says {
        let text = |k: usize| match args.get(k) {
            Some((Arg::Val(Val::Lit(Lit::Str(s))), _)) => Some(s.clone()),
            _ => None,
        };
        let says = text(0).unwrap_or_else(|| self.stopped());
        Says::new(match text(1) {
            Some(site) => format!("{says} ({site})"),
            None => says,
        })
    }

    /// What a stop prints that has no text a device could build.
    fn stopped(&self) -> String {
        format!("`{}` stopped the program", self.f.name)
    }

    /// Goes on only where `holds` does, and prints `says` otherwise.
    fn require(&mut self, holds: usize, says: Says) {
        let line = self.w.path.last().map_or(0, |p| p.line);
        let fail = Row {
            line,
            does: Step::Fail(says),
        };
        self.row(Step::If(holds, Vec::new(), vec![fail]));
    }

    /// The check a row runs, as `direct` runs it.
    fn check(&mut self, check: &Check) -> Result<(), String> {
        let mut says = match (check.rule, &check.guard) {
            (Raises::Row(rule), _) => Says::new(rule.says()),
            (_, Guard::Clause { says, .. }) => Says::new(&**says),
            (_, Guard::Scalar(_, ty)) => Says::new(self.broken(ty)?),
            (_, Guard::Rule(n)) => Says::new(self.broken(self.type_of(*n)?)?),
            _ => return Err("a check with no text".into()),
        };
        let zero = Val::Lit(Lit::Int(0));
        let holds = match &check.guard {
            Guard::Index(base, at) => {
                let length = self.length(base)?;
                let v = self.val(at, PLAIN)?;
                let (text, rest) = vyrn_frontend::trap::ARRAY_INDEX;
                says = Says {
                    text: text.into(),
                    number: Some(v),
                    rest: rest.into(),
                };
                let zero = self.number(PLAIN, 0);
                let from = self.two(BinOp::GtEq, Kind::Bool, v, zero);
                let to = self.two(BinOp::Lt, Kind::Bool, v, length);
                self.both(from, to)
            }
            Guard::NonZero(v) => self.binary(BinOp::NotEq, v, &zero)?,
            Guard::NoOverflow(a, b, bits) => {
                let least = Val::Lit(Lit::Int(i64::MIN >> (64 - u32::from(*bits))));
                let a = self.binary(BinOp::NotEq, a, &least)?;
                let b = self.binary(BinOp::NotEq, b, &Val::Lit(Lit::Int(-1)))?;
                self.either(a, b)
            }
            Guard::Below(v, bits) => {
                let bits = Val::Lit(Lit::Int((*bits).into()));
                let from = self.binary(BinOp::GtEq, v, &zero)?;
                let to = self.binary(BinOp::Lt, v, &bits)?;
                self.both(from, to)
            }
            Guard::Clause { atoms, or, .. } => {
                let mut holds = self.all(atoms)?;
                let mut one = None;
                for case in or {
                    let case = self.all(case)?;
                    one = Some(match one {
                        Some(v) => self.either(v, case),
                        None => case,
                    });
                }
                if let Some(one) = one {
                    holds = self.both(holds, one);
                }
                holds
            }
            Guard::Span(..) | Guard::Range(..) => return Err("a run of elements".into()),
            Guard::Scalar(n, ty) => self.ruled(ty, &Val::Name(*n))?,
            Guard::Rule(n) => self.ruled(self.type_of(*n)?, &Val::Name(*n))?,
        };
        self.require(holds, says);
        Ok(())
    }

    /// The declared type of `n`, whose rule a check runs.
    fn type_of(&self, n: Name) -> Result<&'b str, String> {
        let body = self.body;
        let ty = vyrn_frontend::types::decl_name(&body.names[n.index()].ty);
        ty.ok_or_else(|| "a rule of no named type".into())
    }

    /// What a value that breaks the rule of the type `ty` prints.
    fn broken(&self, ty: &str) -> Result<String, String> {
        let decl = self.w.world.ownership.proto.types().get(ty);
        Ok(vyrn_frontend::trap::validation_of(
            decl.ok_or("a rule of no type")?,
        ))
    }

    /// Whether the `where` rule of the type `ty` holds of `v`: its predicate, which runs as any
    /// function does and takes a record by its fields.
    fn ruled(&mut self, ty: &str, v: &Val) -> Result<usize, String> {
        let pred = (self.w.world).emitted_of(&vyrn_frontend::ctor::pred_name(ty));
        let decl = self.w.world.ownership.proto.types().get(ty);
        let args: Vec<_> = vyrn_frontend::types::predicate_binds(decl.ok_or("a rule of no type")?)
            .into_iter()
            .map(|(name, _, field)| match (field, v) {
                (Some(_), Val::Name(n)) => Arg::Place(Place::Field(Place::Name(*n).into(), name)),
                _ => Arg::Val(v.clone()),
            })
            .map(|arg| (arg, Capability::Read))
            .collect();
        let holds = self.run(pred.ok_or("a `where` rule with no body")?, &[], &args)?;
        one(holds)
    }

    /// The value `rhs` makes of a type with a `where` rule from one of its base, `None` where it
    /// makes none. A row states the check of an integer named ([`Guard::Scalar`]) and of a record
    /// ([`Guard::Rule`]).
    fn refines(&mut self, rhs: &Rhs) -> Result<Option<Vec<usize>>, String> {
        let Rhs::Call {
            callee, args, kind, ..
        } = rhs
        else {
            return Ok(None);
        };
        let types = self.w.world.ownership.proto.types();
        let (Callee::Named | Callee::Proven, [(Arg::Val(v), _)]) = (kind, args.as_slice()) else {
            return Ok(None);
        };
        if types
            .get(callee.as_str())
            .is_none_or(|d| d.predicate.is_none())
        {
            return Ok(None);
        }
        let ty = Type::Named(callee.clone().into());
        let stated = vyrn_frontend::core::check::scalar_arg(rhs, types).is_some()
            || rhs.checks_rule(&self.body.names).is_some();
        if matches!(kind, Callee::Named) && !stated {
            let holds = self.ruled(callee, v)?;
            let says = Says::new(self.broken(callee)?);
            self.require(holds, says);
        }
        self.vals(v, &ty).map(Some)
    }

    /// Whether each of `atoms` holds.
    fn all(&mut self, atoms: &[Atom]) -> Result<usize, String> {
        let mut all = None;
        for a in atoms {
            let kind = self.w.kind(&a.ty)?;
            let (l, r) = (self.side(&a.l, kind)?, self.side(&a.r, kind)?);
            let holds = self.two(a.op, Kind::Bool, l, r);
            all = Some(match all {
                Some(v) => self.both(v, holds),
                None => holds,
            });
        }
        Ok(match all {
            Some(v) => v,
            None => self.number(Kind::Bool, 1),
        })
    }

    /// One side of a clause's comparison, as a `want`.
    fn side(&mut self, side: &Side, want: Kind) -> Result<usize, String> {
        let side = side.alone().ok_or("a `where` clause that adds")?;
        match (&side.of, side.part.as_deref()) {
            (v, None) => self.val(v, want),
            (Val::Name(n), Some(part)) if vyrn_frontend::prelude::is_length(part) => {
                let v = self.length(&Place::Name(*n))?;
                self.converted(v, want)
            }
            (Val::Name(n), Some(part)) => {
                let mut of = Place::Name(*n);
                for f in part.split('.') {
                    of = Place::Field(Box::new(of), f.to_string());
                }
                let v = one(self.read(&of)?)?;
                self.converted(v, want)
            }
            _ => Err("a `where` clause over a part of a value".into()),
        }
    }

    /// The length of the array `base`.
    fn length(&mut self, base: &Place) -> Result<usize, String> {
        if let Some((_, n)) = self.place_type(base).ok().and_then(|ty| self.w.fixed(&ty)) {
            return Ok(self.number(PLAIN, n.into()));
        }
        let a = self.array(base).ok_or("a length of no `read` array")?;
        Ok(self.make(PLAIN, |to| Step::Length(to, a)))
    }

    /// `v` as a `to`.
    fn converted(&mut self, v: usize, to: Kind) -> Result<usize, String> {
        match (self.f.values[v].0, to) {
            (from, to) if from == to => Ok(v),
            (Kind::Many(_, n), Kind::Many(_, m)) if n == m => {
                let all = self.value(to, false);
                self.each(n, |f, k| {
                    let one = f.nth(v, k);
                    let one = f.converted(one, to.one().0)?;
                    f.row(Step::SetNth(all, k, one));
                    Ok(())
                })?;
                Ok(all)
            }
            (Kind::Int(_), Kind::Int(_) | Kind::Float32) => {
                Ok(self.make(to, |t| Step::Convert(t, v)))
            }
            // It takes the nearest integer of 64 bits first, and a narrower one is its low bits.
            (Kind::Float32, Kind::Int(n)) => {
                let wide = Kind::Int(Num { bits: 64, ..n });
                let v = self.make(wide, |t| Step::Convert(t, v));
                self.converted(v, to)
            }
            _ => Err("a conversion no kernel makes".into()),
        }
    }

    /// Number `k` of `v`.
    fn nth(&mut self, v: usize, k: usize) -> usize {
        let (kind, _) = self.f.values[v].0.one();
        self.make(kind, |to| Step::Nth(to, v, k))
    }

    /// Runs `body` for each `k` below `n`.
    fn each(
        &mut self,
        n: u32,
        body: impl FnOnce(&mut Self, usize) -> Result<(), String>,
    ) -> Result<(), String> {
        let (k, zero) = (self.value(PLAIN, false), self.number(PLAIN, 0));
        self.row(Step::Set(k, zero));
        let (rows, ()) = self.block(|f| {
            let n = f.number(PLAIN, n.into());
            let goes = f.two(BinOp::Lt, Kind::Bool, k, n);
            let leave = Row {
                line: 0,
                does: Step::Break,
            };
            f.row(Step::If(goes, Vec::new(), vec![leave]));
            body(f, k)?;
            let one = f.number(PLAIN, 1);
            let next = f.two(BinOp::Add, PLAIN, k, one);
            f.row(Step::Set(k, next));
            Ok(())
        })?;
        self.row(Step::Loop(rows));
        Ok(())
    }

    /// The value of the scalar name `n`.
    fn var(&mut self, n: Name) -> Result<usize, String> {
        match self.held[n.index()] {
            Some(Held::Array(_)) => Err("an array read as a scalar".into()),
            Some(Held::Record(_)) => Err("a record read as a scalar".into()),
            Some(Held::Value(_)) | None => one(self.vars(n)?),
        }
    }

    /// The values the name `n` holds, made where the first row names it.
    fn vars(&mut self, n: Name) -> Result<Vec<usize>, String> {
        if self.held[n.index()].is_none() {
            let mut held = Vec::new();
            for leaf in self.w.leaves(&self.body.names[n.index()].ty) {
                let kind = self.w.kind_of(&leaf)?;
                held.push((leaf.path, Held::Value(self.value(kind, false))));
            }
            self.held[n.index()] = Some(Held::of(held));
        }
        (self.held[n.index()].as_ref())
            .and_then(Held::values)
            .ok_or_else(|| "an array it holds by itself".into())
    }

    /// Sets each of `to` to the value of `from` in its place.
    fn set(&mut self, to: &[usize], from: &[usize]) -> Result<(), String> {
        for (to, from) in to.iter().zip(from) {
            let v = self.converted(*from, self.f.values[*to].0)?;
            self.row(Step::Set(*to, v));
        }
        Ok(())
    }

    /// The kind of `v`; a literal integer has none of its own.
    fn kind_of(&self, v: &Val) -> Result<Option<Kind>, String> {
        match v {
            Val::Name(n) => self.w.kind(&self.body.names[n.index()].ty).map(Some),
            Val::Lit(Lit::Bool(_)) => Ok(Some(Kind::Bool)),
            // No kernel holds a `Float64`.
            Val::Lit(Lit::Float(_)) => Ok(Some(Kind::Float32)),
            Val::Lit(Lit::Int(_) | Lit::Byte(_)) => Ok(None),
            Val::Lit(_) => Err("a literal no kernel holds".into()),
        }
    }

    /// `v` as a `want`.
    fn val(&mut self, v: &Val, want: Kind) -> Result<usize, String> {
        let float = |v: f32| i64::from(v.to_bits());
        let lit = match v {
            Val::Name(n) => {
                let v = self.var(*n)?;
                return self.converted(v, want);
            }
            Val::Lit(Lit::Bool(b)) if want == Kind::Bool => {
                return Ok(self.number(want, i64::from(*b)))
            }
            Val::Lit(Lit::Float(v)) if want == Kind::Float32 => {
                return Ok(self.number(want, float(*v as f32)))
            }
            Val::Lit(Lit::Int(v)) => *v,
            Val::Lit(Lit::Byte(v)) => i64::from(*v),
            Val::Lit(_) => return Err("a literal no kernel holds".into()),
        };
        match want {
            Kind::Int(n) => Ok(self.number(want, validate::wrap(lit, n.bits, n.signed))),
            Kind::Float32 => Ok(self.number(want, float(lit as f32))),
            Kind::Bool => Err("an integer literal as a `Bool`".into()),
            Kind::Many(..) => Err("an array no row makes".into()),
        }
    }

    /// The values of `v` as a `want`, one for each of its leaves.
    fn vals(&mut self, v: &Val, want: &Type) -> Result<Vec<usize>, String> {
        if let Val::Name(n) = v {
            let vs = match &self.held[n.index()] {
                Some(held) if held.values().is_none() => {
                    self.lifted(&held.clone(), &self.body.names[n.index()].ty)?
                }
                _ => self.vars(*n)?,
            };
            return self.fit(vs, &self.body.names[n.index()].ty, want);
        }
        match self.w.kinds(want)?.as_slice() {
            [kind] => Ok(vec![self.val(v, *kind)?]),
            _ => Err("a record no row makes".into()),
        }
    }

    /// `vs`, the leaves of a value of type `from`, as those of a `want`: a record may have more
    /// fields than it, and a union fewer cases, or the record be one of them.
    fn fit(&mut self, vs: Vec<usize>, from: &Type, want: &Type) -> Result<Vec<usize>, String> {
        let (given, wants) = (self.w.leaves(from), self.w.leaves(want));
        let same = given.len() == wants.len()
            && given.len() == vs.len()
            && given.iter().zip(&wants).all(|(a, b)| a.path == b.path);
        if let (false, Some(to)) = (same, self.w.cases(want)) {
            return self.fit_union(&vs, from, &given, &to, &wants);
        }
        let mut out = Vec::new();
        for (i, leaf) in wants.iter().enumerate() {
            let at = match same {
                true => Some(i),
                false => given.iter().position(|g| g.path == leaf.path),
            };
            let kind = self.w.kind_of(leaf)?;
            out.push(match at.and_then(|i| vs.get(i)) {
                Some(v) => self.converted(*v, kind)?,
                // A payload of a case the value is not.
                None if leaf.path.iter().any(|f| f.starts_with('@')) => self.number(kind, 0),
                None => return Err("a record with a field nothing fills".into()),
            });
        }
        Ok(out)
    }

    /// [`Frame::fit`] into the union of `to`, whose leaves are `wants`.
    fn fit_union(
        &mut self,
        vs: &[usize],
        from: &Type,
        given: &[Leaf],
        to: &[EnumVariant],
        wants: &[Leaf],
    ) -> Result<Vec<usize>, String> {
        let at = |name: &str| to.iter().position(|c| c.name == name);
        let other = || format!("a `{from}` as another union");
        // The number of the case, and the leaf of `from` that each payload is.
        let (case, name) = match self.w.cases(from) {
            Some(cases) => {
                let was = *vs.first().ok_or_else(other)?;
                let case = self.value(PLAIN, false);
                self.row(Step::Set(case, was));
                for (n, c) in cases.iter().enumerate() {
                    let n = n as i64;
                    let to = at(&c.name).ok_or_else(other)? as i64;
                    if to != n {
                        let n = self.number(PLAIN, n);
                        let is = self.two(BinOp::Eq, Kind::Bool, was, n);
                        let (rows, ()) = self.block(|f| {
                            let to = f.number(PLAIN, to);
                            f.row(Step::Set(case, to));
                            Ok(())
                        })?;
                        self.row(Step::If(is, rows, Vec::new()));
                    }
                }
                (case, None)
            }
            None => {
                let name = vyrn_frontend::types::decl_name(from).ok_or_else(other)?;
                let n = at(name).ok_or_else(other)?;
                (self.number(PLAIN, n as i64), Some(name))
            }
        };
        let types = self.w.world.ownership.proto.types();
        let stored = vyrn_frontend::types::case_fields(from, types);
        let mut out = Vec::new();
        for leaf in wants {
            let kind = self.w.kind_of(leaf)?;
            let held = match (leaf.case, name) {
                (None, _) => {
                    out.push(case);
                    continue;
                }
                (_, None) => given.iter().position(|g| g.path == leaf.path),
                (_, Some(name)) => given.iter().position(|g| {
                    let field = stored.iter().position(|f| Some(&f.name) == g.path.first());
                    field.is_some_and(|i| {
                        let path = [&[payload(name, i)], &g.path[1..]].concat();
                        path == leaf.path
                    })
                }),
            };
            out.push(match held {
                Some(i) => self.converted(vs[i], kind)?,
                None => self.number(kind, 0),
            });
        }
        Ok(out)
    }

    /// The leaves of a `ty` that `cells` hold as memory does ([`verdict::cells`]).
    fn unpacked(
        &mut self,
        cells: Vec<(Vec<String>, Held)>,
        ty: &Type,
    ) -> Result<Vec<(Vec<String>, Held)>, String> {
        let leaves = self.w.leaves(ty);
        if leaves.iter().all(|l| l.case.is_none() && l.many.is_empty()) {
            return Ok(cells);
        }
        let mut out = Vec::new();
        for leaf in leaves {
            if leaf.many.is_empty() {
                let held = self.cell(&cells, &leaf, 0)?;
                out.push((leaf.path, held));
                continue;
            }
            // One the program holds is an array of the device, whose elements stay there.
            let whole = leaf.path.iter().position(|f| f == EACH).unwrap_or(0);
            let whole = leaf.path[..whole].to_vec();
            if let Some(held) = cells.iter().find(|(path, _)| *path == whole) {
                if !out.contains(held) {
                    out.push(held.clone());
                }
                continue;
            }
            let kind = self.w.kind_of(&leaf)?;
            let all = self.value(kind, false);
            for k in 0..kind.one().1.unwrap_or(0) {
                let Held::Value(v) = self.cell(&cells, &leaf, k)? else {
                    return Err("a fixed array of arrays".into());
                };
                let k = self.number(PLAIN, k.into());
                self.row(Step::SetNth(all, k, v));
            }
            out.push((leaf.path, Held::Value(all)));
        }
        Ok(out)
    }

    /// Number `k` of `leaf`, which `cells` hold as memory does.
    fn cell(&mut self, cells: &[(Vec<String>, Held)], leaf: &Leaf, k: u32) -> Result<Held, String> {
        let path = leaf.path_of(k);
        let find = |path: &[String]| cells.iter().find(|(p, _)| p == path).map(|c| c.1.clone());
        let held = match leaf.case {
            None => find(&path),
            Some((_, word)) => {
                let union = path.iter().position(|f| f.starts_with('@'));
                let union = &path[..union.unwrap_or(0)];
                match find(&[union, &[verdict::word(word)]].concat()) {
                    Some(Held::Value(v)) => {
                        let kind = self.w.kind(&leaf.ty)?;
                        Some(Held::Value(self.of_word(v, kind)?))
                    }
                    _ => None,
                }
            }
        };
        held.ok_or_else(|| "a part with no place in memory".into())
    }

    /// [`Frame::unpacked`] of values.
    fn opened(&mut self, cells: Vec<usize>, ty: &Type) -> Result<Vec<usize>, String> {
        let paths = verdict::cells(ty, self.w.world.ownership.proto.types()).into_iter();
        let held = paths
            .zip(cells)
            .map(|((path, _), v)| (path, Held::Value(v)));
        let held = self.unpacked(held.collect(), ty)?;
        let values = Held::Record(held).values();
        values.ok_or_else(|| "a record with an array".into())
    }

    /// `vs`, the leaves of a `ty`, as memory holds it.
    fn packed(&mut self, vs: Vec<usize>, ty: &Type) -> Result<Vec<usize>, String> {
        let leaves = self.w.leaves(ty);
        if leaves.iter().all(|l| l.case.is_none() && l.many.is_empty()) {
            return Ok(vs);
        }
        let mut out = Vec::new();
        for (path, _) in verdict::cells(ty, self.w.world.ownership.proto.types()) {
            let (path, at) = leaf_of(&path);
            if let Some(i) = leaves.iter().position(|l| l.path == path) {
                out.push(self.number_of(vs[i], &leaves[i], &at));
                continue;
            }
            let (field, union) = path.split_last().ok_or("a union with no words")?;
            let case = [union, &[verdict::CASE.to_string()]].concat();
            let case =
                (leaves.iter().position(|l| l.path == case)).ok_or("a union with no case")?;
            let case = self.number_of(vs[case], &leaves[case], &at);
            // The word is the payload of the case the value is.
            let word = self.number(PLAIN, 0);
            let held = self.value(PLAIN, false);
            self.row(Step::Set(held, word));
            for (leaf, v) in leaves.iter().zip(&vs) {
                let Some((n, word)) = leaf.case else { continue };
                if verdict::word(word) != *field || !leaf.path.starts_with(union) {
                    continue;
                }
                let n = self.number(PLAIN, n as i64);
                let is = self.two(BinOp::Eq, Kind::Bool, case, n);
                let (rows, ()) = self.block(|f| {
                    let v = f.number_of(*v, leaf, &at);
                    let v = f.to_word(v)?;
                    f.row(Step::Set(held, v));
                    Ok(())
                })?;
                self.row(Step::If(is, rows, Vec::new()));
            }
            out.push(held);
        }
        Ok(out)
    }

    /// The number of `v`, which is `leaf`, at the elements `at` of its fixed arrays.
    fn number_of(&mut self, v: usize, leaf: &Leaf, at: &[usize]) -> usize {
        if leaf.many.is_empty() {
            return v;
        }
        let flat = (leaf.many.iter().zip(at)).fold(0, |k, (n, i)| k * *n as usize + i);
        let k = self.number(PLAIN, flat as i64);
        self.nth(v, k)
    }

    /// The `kind` a word of a union holds.
    fn of_word(&mut self, v: usize, kind: Kind) -> Result<usize, String> {
        match kind {
            Kind::Int(_) => self.converted(v, kind),
            Kind::Bool => {
                let zero = self.number(PLAIN, 0);
                Ok(self.two(BinOp::NotEq, Kind::Bool, v, zero))
            }
            Kind::Float32 => {
                let bits = self.converted(v, BITS)?;
                Ok(self.make(kind, |to| Step::Bits(to, bits)))
            }
            Kind::Many(..) => Err("a fixed array in a word".into()),
        }
    }

    /// The word a union holds `v` in.
    fn to_word(&mut self, v: usize) -> Result<usize, String> {
        match self.f.values[v].0 {
            Kind::Int(_) => self.converted(v, PLAIN),
            Kind::Bool => {
                let (word, zero) = (self.value(PLAIN, false), self.number(PLAIN, 0));
                self.row(Step::Set(word, zero));
                let (rows, ()) = self.block(|f| {
                    let one = f.number(PLAIN, 1);
                    f.row(Step::Set(word, one));
                    Ok(())
                })?;
                self.row(Step::If(v, rows, Vec::new()));
                Ok(word)
            }
            Kind::Float32 => {
                let bits = self.make(BITS, |to| Step::Bits(to, v));
                self.converted(bits, PLAIN)
            }
            Kind::Many(..) => Err("a fixed array in a word".into()),
        }
    }

    /// The type of what `place` names.
    fn place_type(&self, place: &Place) -> Result<Type, String> {
        let types = self.w.world.ownership.proto.types();
        let of = |base: &Place| {
            Ok::<_, String>(vyrn_frontend::types::resolve(
                &self.place_type(base)?,
                types,
            ))
        };
        match place {
            Place::Name(n) => Ok(self.body.names[n.index()].ty.clone()),
            Place::Field(base, f) => {
                let whole = of(base)?;
                let fields = vyrn_frontend::types::record_fields(&whole, types);
                let field = fields
                    .iter()
                    .flat_map(|fs| fs.iter())
                    .find(|x| x.name == *f);
                // An array's one field is its length.
                Ok(field.map_or(Type::Int, |f| f.ty.clone()))
            }
            Place::Elem(base, _) => {
                (of(base)?.elem().cloned()).ok_or("an element of no array".into())
            }
            _ => Err("a place no kernel reads".into()),
        }
    }

    /// What `place` is; `None` where it is neither what a name holds nor an element's.
    fn spot(&self, place: &Place) -> Option<Spot> {
        match place {
            Place::Name(n) => (self.held[n.index()].clone()).map(|h| Spot::Held(h, Vec::new())),
            Place::Field(base, f) => match self.spot(base)? {
                Spot::Held(held, at) => held.field(f).map(|held| Spot::Held(held, at)),
                Spot::Element(a, at, mut way) => {
                    way.push(Way::Field(f.clone()));
                    Some(Spot::Element(a, at, way))
                }
            },
            Place::Elem(base, i) => match self.spot(base)? {
                Spot::Held(Held::Array(a), _) => Some(Spot::Element(a, i.clone(), Vec::new())),
                Spot::Held(held, mut at) => {
                    let (_, n) = self.w.fixed(&self.place_type(base).ok()?)?;
                    at.push((i.clone(), n));
                    held.field(EACH).map(|held| Spot::Held(held, at))
                }
                Spot::Element(a, at, mut way) => {
                    let (_, n) = self.w.fixed(&self.place_type(base).ok()?)?;
                    way.push(Way::At(i.clone(), n));
                    Some(Spot::Element(a, at, way))
                }
            },
            _ => None,
        }
    }

    /// What `place` is, where a row bound it whole.
    fn whole(&self, place: &Place) -> Option<Held> {
        match self.spot(place)? {
            Spot::Held(held, at) if at.is_empty() => Some(held),
            _ => None,
        }
    }

    /// The array `place` names, if it names one.
    fn array(&self, place: &Place) -> Option<usize> {
        match self.whole(place) {
            Some(Held::Array(a)) => Some(a),
            _ => None,
        }
    }

    /// `place` with its indices computed; `None` where [`Frame::spot`] is.
    fn site(&mut self, place: &Place) -> Result<Option<Site>, String> {
        Ok(Some(match self.spot(place) {
            None => return Ok(None),
            Some(Spot::Held(held, at)) => {
                let vs = match held.values() {
                    Some(vs) => vs,
                    None => self.lifted(&held, &self.place_type(place)?)?,
                };
                let mut from = None;
                for (i, n) in at {
                    let i = self.val(&i, PLAIN)?;
                    from = Some(match from {
                        None => i,
                        Some(from) => {
                            let n = self.number(PLAIN, n.into());
                            let from = self.two(BinOp::Mul, PLAIN, from, n);
                            self.two(BinOp::Add, PLAIN, from, i)
                        }
                    });
                }
                Site::Held(vs, from)
            }
            Some(Spot::Element(a, at, way)) => {
                let at = self.val(&at, PLAIN)?;
                let mut steps = Vec::new();
                for step in way {
                    steps.push(match step {
                        Way::Field(f) => Ok(f),
                        Way::At(Val::Lit(Lit::Int(k)), _) => Ok(verdict::item(k as usize)),
                        Way::At(i, n) => Err((self.val(&i, PLAIN)?, n)),
                    });
                }
                Site::Element(a, at, steps)
            }
        }))
    }

    /// `held`, a `ty`, by its [`Writer::leaves`]: each fixed array the program holds is read whole.
    fn settled(&mut self, held: &Held, ty: &Type) -> Result<Held, String> {
        let mut out = Vec::new();
        for (path, leaf) in verdict::leaves(ty, self.w.world.ownership.proto.types()) {
            let held = path.iter().try_fold(held.clone(), |h, f| h.field(f));
            let held = held.ok_or("a field nothing fills")?;
            let (a, (elem, n)) = match (held, self.w.fixed(&leaf)) {
                (Held::Array(a), Some(fixed)) => (a, fixed),
                (Held::Record(inside), _) => {
                    let whole = |(p, held): (Vec<String>, _)| ([&path[..], &p].concat(), held);
                    out.extend(inside.into_iter().map(whole));
                    continue;
                }
                (held, _) => {
                    out.push((path, held));
                    continue;
                }
            };
            let mut all = Vec::new();
            for kind in self.w.kinds(&leaf)? {
                all.push(self.value(kind, false));
            }
            self.each(n, |f, k| {
                let one = f.get(&Site::Element(a, k, Vec::new()), &elem)?;
                f.put(&Site::Held(all.clone(), Some(k)), &elem, one)
            })?;
            for (leaf, v) in self.w.leaves(&leaf).into_iter().zip(all) {
                out.push(([&path[..], &leaf.path].concat(), Held::Value(v)));
            }
        }
        Ok(Held::of(out))
    }

    /// The values of `held`, a `ty`.
    fn lifted(&mut self, held: &Held, ty: &Type) -> Result<Vec<usize>, String> {
        let values = self.settled(held, ty)?.values();
        values.ok_or_else(|| "an array read as a value".into())
    }

    /// The values at `place`.
    fn read(&mut self, place: &Place) -> Result<Vec<usize>, String> {
        match (self.site(place)?, place) {
            (Some(site), _) => self.get(&site, &self.place_type(place)?),
            (None, Place::Name(n)) => self.vars(*n),
            (None, Place::Elem(..)) => Err("an element of no `read` array".into()),
            // An array's one field is its length.
            (None, Place::Field(base, _)) => Ok(vec![self.length(base)?]),
            (None, Place::Global(_)) => Err("a read of module state".into()),
            (None, Place::Key(..)) => Err("a read of a map".into()),
        }
    }

    /// The leaves of the `ty` at `site`.
    fn get(&mut self, site: &Site, ty: &Type) -> Result<Vec<usize>, String> {
        match site {
            Site::Held(vs, None) => Ok(vs.clone()),
            Site::Held(vs, Some(from)) => {
                let mut out = Vec::new();
                for (v, kind) in vs.iter().zip(self.w.kinds(ty)?) {
                    let Some(n) = kind.one().1 else {
                        out.push(self.nth(*v, *from));
                        continue;
                    };
                    let part = self.value(kind, false);
                    self.each(n, |f, k| {
                        let at = f.within(*from, n, k);
                        let one = f.nth(*v, at);
                        f.row(Step::SetNth(part, k, one));
                        Ok(())
                    })?;
                    out.push(part);
                }
                Ok(out)
            }
            Site::Element(a, at, steps) => {
                let cells = verdict::cells(ty, self.w.world.ownership.proto.types());
                let mut out = Vec::new();
                if steps.iter().all(Result::is_ok) {
                    let way: Vec<String> = steps.iter().flatten().cloned().collect();
                    for (path, _) in cells {
                        let part = self.part(*a, &[&way[..], &path].concat())?;
                        out.push(self.load(*a, *at, part));
                    }
                } else {
                    for (_, cell) in &cells {
                        let kind = self.w.kind(cell)?;
                        out.push(self.value(kind, false));
                    }
                    self.reach(steps, &mut Vec::new(), &mut |f, way| {
                        for ((path, _), to) in cells.iter().zip(&out) {
                            let part = f.part(*a, &[way, path].concat())?;
                            let v = f.load(*a, *at, part);
                            f.row(Step::Set(*to, v));
                        }
                        Ok(())
                    })?;
                }
                self.opened(out, ty)
            }
        }
    }

    /// Stores `vs`, the leaves of a `ty`, at `site`.
    fn put(&mut self, site: &Site, ty: &Type, vs: Vec<usize>) -> Result<(), String> {
        match site {
            Site::Held(to, None) => self.set(to, &vs),
            Site::Held(to, Some(from)) => {
                for (to, v) in to.iter().zip(vs) {
                    let want = self.f.values[*to].0.one().0;
                    let Some(n) = self.f.values[v].0.one().1 else {
                        let v = self.converted(v, want)?;
                        self.row(Step::SetNth(*to, *from, v));
                        continue;
                    };
                    self.each(n, |f, k| {
                        let at = f.within(*from, n, k);
                        let one = f.nth(v, k);
                        let one = f.converted(one, want)?;
                        f.row(Step::SetNth(*to, at, one));
                        Ok(())
                    })?;
                }
                Ok(())
            }
            Site::Element(a, at, steps) => {
                if !self.arrays[*a].written {
                    return Err("a store into an array it only reads".into());
                }
                let cells = verdict::cells(ty, self.w.world.ownership.proto.types());
                let vs = self.packed(vs, ty)?;
                self.reach(steps, &mut Vec::new(), &mut |f, way| {
                    for ((path, _), v) in cells.iter().zip(&vs) {
                        let part = f.part(*a, &[way, path].concat())?;
                        f.store(*a, *at, part, *v)?;
                    }
                    Ok(())
                })
            }
        }
    }

    /// Number `k` of run `from` of `n` numbers.
    fn within(&mut self, from: usize, n: u32, k: usize) -> usize {
        let n = self.number(PLAIN, n.into());
        let from = self.two(BinOp::Mul, PLAIN, from, n);
        self.two(BinOp::Add, PLAIN, from, k)
    }

    /// Runs `act` with the path that `steps` are below `way`. A part of an element has a number,
    /// so an index that is computed asks each.
    #[allow(clippy::type_complexity)]
    fn reach(
        &mut self,
        steps: &[Result<String, (usize, u32)>],
        way: &mut Vec<String>,
        act: &mut dyn FnMut(&mut Self, &[String]) -> Result<(), String>,
    ) -> Result<(), String> {
        let Some((step, rest)) = steps.split_first() else {
            return act(self, way);
        };
        match step {
            Ok(f) => {
                way.push(f.clone());
                self.reach(rest, way, act)?;
                way.pop();
            }
            Err((i, n)) => {
                for k in 0..*n {
                    let at = self.number(PLAIN, k.into());
                    let is = self.two(BinOp::Eq, Kind::Bool, *i, at);
                    way.push(verdict::item(k as usize));
                    let (rows, ()) = self.block(|f| f.reach(rest, way, act))?;
                    way.pop();
                    self.row(Step::If(is, rows, Vec::new()));
                }
            }
        }
        Ok(())
    }

    /// The number of the part at `path` of an element of array `a`.
    fn part(&self, a: usize, path: &[String]) -> Result<usize, String> {
        let parts = &self.arrays[a].element.parts;
        let at = parts.iter().position(|p| p.path == path);
        at.ok_or_else(|| "a part its element does not have".into())
    }

    /// Part `part` of element `at` of array `a`.
    fn load(&mut self, a: usize, at: usize, part: usize) -> usize {
        let kind = self.arrays[a].element.parts[part].kind;
        // The turn only joins a value to a total, so it does that to what joins to nothing.
        if let (Some(op), Kind::Int(n)) = (self.arrays[a].total, kind) {
            let none = if op == BinOp::BitAnd { -1 } else { 0 };
            return self.number(kind, validate::wrap(none, n.bits, n.signed));
        }
        self.make(kind, |to| Step::Load(to, a, at, part))
    }

    /// Stores `v` as part `part` of element `at` of array `a`.
    fn store(&mut self, a: usize, at: usize, part: usize, v: usize) -> Result<(), String> {
        let v = self.converted(v, self.arrays[a].element.parts[part].kind)?;
        self.row(match self.arrays[a].total {
            // A total is an integer, so its element is one part.
            Some(op) => Step::Join(op, a, at, v),
            None => Step::Store(a, at, part, v),
        });
        Ok(())
    }

    /// Stores `value` in the element or field `place`.
    fn write(&mut self, place: &Place, value: &Val) -> Result<(), String> {
        let ty = self.place_type(place)?;
        if self
            .whole(place)
            .is_some_and(|held| held.values().is_none())
        {
            let from = self.vals(value, &ty)?;
            return self.fill(place, from);
        }
        let site = self.site(place)?;
        let site = site.ok_or("a store into no array it holds")?;
        let from = self.vals(value, &ty)?;
        self.put(&site, &ty, from)
    }

    /// The values `rhs` makes, one for each leaf of its type.
    fn rhs(&mut self, rhs: &Rhs) -> Result<Vec<usize>, String> {
        match rhs {
            Rhs::Val(Val::Name(n)) => self.read(&Place::Name(*n)),
            Rhs::Val(v) => {
                let kind = self.kind_of(v)?.unwrap_or(PLAIN);
                Ok(vec![self.val(v, kind)?])
            }
            Rhs::Read(p) => self.read(p),
            Rhs::Prim(Op::Un(op), vs, _) if vs.len() == 1 => Ok(vec![self.unary(*op, &vs[0])?]),
            Rhs::Prim(Op::Bin(op), vs, _) if vs.len() == 2 => {
                Ok(vec![self.binary(*op, &vs[0], &vs[1])?])
            }
            Rhs::Prim(Op::Conv(to), vs, _) if vs.len() == 1 => {
                let to = self.w.kind(to)?;
                Ok(vec![self.val(&vs[0], to)?])
            }
            Rhs::Call { .. } => self.call(rhs),
            Rhs::Prim(..) | Rhs::Take(_) | Rhs::Make(..) => Err("a value no kernel makes".into()),
        }
    }

    /// The values of the record `ty` whose field `fields[i]` is `vs[i]`, in the order of its
    /// leaves.
    fn record(&mut self, ty: &Type, fields: &[String], vs: &[Val]) -> Result<Vec<usize>, String> {
        let types = self.w.world.ownership.proto.types();
        let declared = vyrn_frontend::types::record_fields(ty, types)
            .ok_or("a record of a type it does not know")?;
        let mut out = Vec::new();
        for (f, _) in layout::in_layout_order(&declared, types) {
            let given = fields.iter().zip(vs).find(|(n, _)| **n == f.name);
            let (_, v) = given.ok_or("a record with a field nothing fills")?;
            out.extend(self.vals(v, &f.ty)?);
        }
        Ok(out)
    }

    /// The values of the fixed array `ty` of `vs`.
    fn items(&mut self, ty: &Type, vs: &[Val]) -> Result<Vec<usize>, String> {
        let (elem, _) =
            (self.w.fixed(ty)).ok_or_else(|| format!("a `{ty}`, which no kernel holds"))?;
        let mut all = Vec::new();
        for kind in self.w.kinds(ty)? {
            all.push(self.value(kind, false));
        }
        for (k, v) in vs.iter().enumerate() {
            let at = self.number(PLAIN, k as i64);
            let one = self.vals(v, &elem)?;
            self.put(&Site::Held(all.clone(), Some(at)), &elem, one)?;
        }
        Ok(all)
    }

    /// The values of the case `name` of the union `ty`, whose payloads are `args`.
    fn case(
        &mut self,
        ty: &Type,
        name: &str,
        args: &[(Arg, Capability)],
    ) -> Result<Vec<usize>, String> {
        let cases = self.w.cases(ty).ok_or("a case of no union")?;
        let n = cases.iter().position(|c| c.name == name);
        let n = n.ok_or("a case its union does not have")?;
        let mut given = Vec::new();
        for ((arg, _), ty) in args.iter().zip(&cases[n].payload) {
            if *ty == Type::Unit {
                continue;
            }
            given.extend(match arg {
                Arg::Val(v) => self.vals(v, ty)?,
                Arg::Place(p) => {
                    let vs = self.read(p)?;
                    self.fit(vs, &self.place_type(p)?, ty)?
                }
            });
        }
        let mut given = given.into_iter();
        let mut out = Vec::new();
        for leaf in self.w.leaves(ty) {
            let kind = self.w.kind_of(&leaf)?;
            out.push(match leaf.case {
                None => self.number(PLAIN, n as i64),
                Some((of, _)) if of == n => given.next().ok_or("a case with no payload")?,
                Some(_) => self.number(kind, 0),
            });
        }
        Ok(out)
    }

    /// The values a call answers.
    fn call(&mut self, rhs: &Rhs) -> Result<Vec<usize>, String> {
        if let Some(made) = self.refines(rhs)? {
            return Ok(made);
        }
        let Rhs::Call {
            callee,
            kind,
            args,
            solved,
            targets,
            ret,
            ..
        } = rhs
        else {
            return Err("no call".into());
        };
        if let (vyrn_lower::core::COPY, [(arg, _)]) = (callee.as_str(), args.as_slice()) {
            return self.copied(arg);
        }
        if let Some(Spec::Away(op)) = vyrn_frontend::prelude::intrinsic_op(callee).map(|o| &o.spec)
        {
            return Ok(vec![self.on_device(*op, callee, args)?]);
        }
        // Who runs the turns of a loop in a turn: the device that runs the turn.
        let op = vyrn_frontend::prelude::intrinsic_op(callee);
        if op.is_some_and(|o| matches!(o.spec, Spec::DeviceTurns)) {
            return Ok(vec![self.number(PLAIN, 1)]);
        }
        if let ("filled", [(Arg::Val(v), _)], Some(Type::App(..))) =
            (callee.as_str(), &args[..], ret)
        {
            return self.filled(v, ret.as_ref().ok_or("an array of no type")?);
        }
        if let Some(v) = self.instruction(callee, args)? {
            return Ok(vec![v]);
        }
        let world = self.w.world;
        let body = match (kind, Target::called(callee, targets)) {
            (Callee::Bound, Some(t)) => target_body(world, t),
            (Callee::Bound, None) => world.emitted_of(callee).map(Cow::Borrowed),
            (Callee::Fn(id), _) => {
                let f = &self.w.program.functions[id.index()];
                let args = f.type_params.iter().map(|p| {
                    let solved = solved.iter().find(|(n, _)| *n == p.name);
                    solved.map(|(_, b)| b.clone())
                });
                let args = args.collect::<Option<Vec<_>>>();
                match args.as_deref() {
                    Some([]) => world.emitted_at(*id),
                    Some(args) => world.emitted_of(&vyrn_lower::spell(&f.name, args)),
                    None => None,
                }
                .map(Cow::Borrowed)
            }
            _ => return Err(format!("a call to `{callee}`")),
        };
        let body = body.ok_or("a call to a function with no body")?;
        if targets.is_empty() || matches!(kind, Callee::Bound) {
            if let (Some(id), Some(Target::Lambda(_, _, Type::Fn(_, ret), _))) =
                (body.id, targets.first())
            {
                self.w.returns.insert(id, (**ret).clone());
            }
            return self.run(&body, targets, args);
        }
        let unknown = "a call that passes on a function the compiler does not know";
        let types = body.params.iter().map(|n| &body.names[n.index()].ty);
        let args = vyrn_lower::core::in_order(types, targets, args).ok_or(unknown)?;
        let takes = |n: &Name| matches!(body.names[n.index()].ty, Type::Fn(..));
        let taken = body.params.iter().copied().filter(takes);
        let bound: Vec<_> = taken.zip(targets.iter().cloned()).collect();
        let body = vyrn_lower::core::specialize(&body, &bound).ok_or(unknown)?;
        self.run(&body, targets, &args)
    }

    /// The values of a `ty`, a fixed array with `v` as each element.
    fn filled(&mut self, v: &Val, ty: &Type) -> Result<Vec<usize>, String> {
        let (elem, n) = self
            .w
            .fixed(ty)
            .ok_or("a `filled` that is no fixed array")?;
        let kinds = self.w.kinds(ty)?;
        if let (Val::Lit(_), [kind]) = (v, kinds.as_slice()) {
            let one = self.val(v, kind.one().0)?;
            if let Some(Row {
                does: Step::Const(_, bits),
                ..
            }) = self
                .f
                .rows
                .pop_if(|r| matches!(r.does, Step::Const(to, _) if to == one))
            {
                let all = self.value(*kind, false);
                self.row(Step::Const(all, bits));
                return Ok(vec![all]);
            }
        }
        let one = self.vals(v, &elem)?;
        let all: Vec<usize> = kinds.into_iter().map(|k| self.value(k, false)).collect();
        self.each(n, |f, k| {
            f.put(&Site::Held(all.clone(), Some(k)), &elem, one.clone())
        })?;
        Ok(all)
    }

    /// What a call that is one instruction answers; `None` for any other.
    fn instruction(
        &mut self,
        callee: &str,
        args: &[(Arg, Capability)],
    ) -> Result<Option<usize>, String> {
        let [(Arg::Val(v), _)] = args else {
            return Ok(None);
        };
        if let Some(Spec::Bits(from, to)) = vyrn_lower::core::builtin_row(callee, false) {
            let (Ok(from), Ok(to)) = (self.w.kind(from), self.w.kind(to)) else {
                return Ok(None);
            };
            let v = self.val(v, from)?;
            return Ok(Some(self.make(to, |to| Step::Bits(to, v))));
        }
        if callee == "@sqrt" {
            if self.kind_of(v)? != Some(Kind::Float32) {
                return Err("a square root of a `Float64`".into());
            }
            let v = self.val(v, Kind::Float32)?;
            return Ok(Some(
                self.make(Kind::Float32, |to| Step::Unary(Alone::Root, to, v)),
            ));
        }
        let does = match callee {
            "@clz" => Alone::Leading,
            "@ctz" => Alone::Trailing,
            "@popcount" => Alone::Ones,
            _ => return Ok(None),
        };
        let kind = self.kind_of(v)?.unwrap_or(PLAIN);
        let v = self.val(v, kind)?;
        Ok(Some(self.make(kind, |to| Step::Unary(does, to, v))))
    }

    /// What an operation on an array a device holds answers in a run, where each array is.
    fn on_device(
        &mut self,
        op: Away,
        callee: &str,
        args: &[(Arg, Capability)],
    ) -> Result<usize, String> {
        match (op, args) {
            (Away::Home, _) => Ok(self.number(Kind::Bool, 1)),
            (Away::Count, [(Arg::Val(Val::Name(n)), _)]) => self.length(&Place::Name(*n)),
            (Away::Count, [(Arg::Place(p), _)]) => self.length(p),
            _ => Err(format!("a call to `{callee}`")),
        }
    }

    /// The values a copy of `arg` is: a kernel holds each value by itself.
    fn copied(&mut self, arg: &Arg) -> Result<Vec<usize>, String> {
        match arg {
            Arg::Val(Val::Name(n)) => self.read(&Place::Name(*n)),
            Arg::Val(v) => {
                let kind = self.kind_of(v)?.ok_or("a copy of an untyped value")?;
                Ok(vec![self.val(v, kind)?])
            }
            Arg::Place(p) => self.read(p),
        }
    }

    /// The values `body` answers for `args`.
    fn run(
        &mut self,
        body: &Body,
        targets: &[Target],
        args: &[(Arg, Capability)],
    ) -> Result<Vec<usize>, String> {
        if args.len() != body.params.len() {
            return Err("a call with arguments its function does not take".into());
        }
        let (mut given, mut arrays, mut through) = (Vec::new(), Vec::new(), Vec::new());
        let mut back = Vec::new();
        let modified: Vec<bool> = (args.iter())
            .map(|(_, c)| *c == Capability::Modify)
            .collect();
        for ((arg, c), p) in args.iter().zip(&body.params) {
            let ty = &body.names[p.index()].ty;
            if self.w.text(ty) {
                continue;
            }
            let whole = match arg {
                Arg::Val(Val::Name(n)) => self.whole(&Place::Name(*n)),
                Arg::Val(_) => None,
                Arg::Place(p) => self.whole(p),
            };
            // A fixed array of the program's goes to a function as one of its values.
            let fixed = |leaves: Vec<Leaf>| leaves.iter().any(|l| !l.many.is_empty());
            let whole = match whole {
                Some(held) if held.values().is_none() && fixed(self.w.leaves(ty)) => {
                    let settled = self.settled(&held, ty)?;
                    if let (Capability::Modify, Some(vs)) = (c, settled.values()) {
                        let place = match arg {
                            Arg::Val(Val::Name(n)) => Place::Name(*n),
                            Arg::Place(p) => p.clone(),
                            Arg::Val(_) => return Err("a call that modifies no place".into()),
                        };
                        back.push((place, vs));
                    }
                    Some(settled)
                }
                whole => whole,
            };
            if let Some(held) = whole {
                let leaves = match held {
                    Held::Record(leaves) => leaves,
                    one => vec![(Vec::new(), one)],
                };
                // A parameter is of its own type, which a number's name may not be.
                let wants = self.w.leaves(ty);
                // Nor may a union have its cases.
                let same = leaves.len() == wants.len()
                    && leaves.iter().zip(&wants).all(|(a, b)| a.0 == b.path);
                if let (false, Some(vs)) = (same, Held::Record(leaves.clone()).values()) {
                    if *c == Capability::Modify {
                        return Err("a call that modifies a value of another type".into());
                    }
                    let from = match arg {
                        Arg::Val(Val::Name(n)) => self.body.names[n.index()].ty.clone(),
                        Arg::Place(p) => self.place_type(p)?,
                        Arg::Val(_) => ty.clone(),
                    };
                    given.extend(self.fit(vs, &from, ty)?);
                    continue;
                }
                for ((_, leaf), want) in leaves.into_iter().zip(wants) {
                    given.push(match leaf {
                        Held::Array(a) => {
                            arrays.push(self.arrays[a].clone());
                            a
                        }
                        Held::Value(v) if *c == Capability::Modify => v,
                        Held::Value(v) => self.converted(v, self.w.kind_of(&want)?)?,
                        Held::Record(_) => return Err("a record in a leaf".into()),
                    });
                }
                continue;
            }
            if *c == Capability::Modify {
                let place = match arg {
                    Arg::Val(Val::Name(n)) | Arg::Place(Place::Name(n)) => {
                        given.extend(self.vars(*n)?);
                        continue;
                    }
                    Arg::Place(p) => p,
                    Arg::Val(_) => return Err("a call that modifies no place".into()),
                };
                // A call takes a value of the function, so an element goes through some.
                let site = self.site(place)?;
                let site = site.ok_or("a store into no array it holds")?;
                let of = self.place_type(place)?;
                let vs = self.get(&site, &of)?;
                let mut vars = Vec::new();
                for v in self.fit(vs, &of, ty)? {
                    let var = self.value(self.f.values[v].0, false);
                    self.row(Step::Set(var, v));
                    vars.push(var);
                }
                given.extend(&vars);
                through.push((site, vars, ty.clone(), of));
                continue;
            }
            match arg {
                Arg::Val(v) => given.extend(self.vals(v, ty)?),
                Arg::Place(p) => {
                    let vs = self.read(p)?;
                    given.extend(self.fit(vs, &self.place_type(p)?, ty)?);
                }
            }
        }
        let callee = (self.w).function(body, targets, &arrays, &modified, None, self.splits)?;
        let results = self.w.results(body, false)?.into_iter();
        let to = results.map(|kind| self.value(kind, kind.one().1.is_none()));
        let to: Vec<usize> = to.collect();
        self.row(Step::Call(callee, to.clone(), given));
        for (site, vars, ty, of) in through {
            let vs = self.fit(vars, &ty, &of)?;
            self.put(&site, &of, vs)?;
        }
        for (place, vs) in back {
            self.fill(&place, vs)?;
        }
        Ok(to)
    }

    fn unary(&mut self, op: UnOp, v: &Val) -> Result<usize, String> {
        let kind = self.kind_of(v)?.unwrap_or(PLAIN);
        let v = self.val(v, kind)?;
        let does = match (op, kind) {
            (UnOp::Not, Kind::Bool) | (UnOp::BitNot, Kind::Int(_)) => Alone::Not,
            (UnOp::Neg, Kind::Int(_) | Kind::Float32) => Alone::Negate,
            _ => return Err(format!("`{op:?}` on its operand")),
        };
        Ok(self.make(kind, |to| Step::Unary(does, to, v)))
    }

    /// The kind `l op r` runs at, as `direct` picks it: a plain `Int` on the left takes the
    /// width of a sized name on the right.
    fn width(&self, l: &Val, r: &Val) -> Result<Kind, String> {
        let left = self.kind_of(l)?.unwrap_or(PLAIN);
        Ok(match self.kind_of(r)? {
            Some(right) if left == PLAIN => right,
            _ => left,
        })
    }

    fn binary(&mut self, op: BinOp, l: &Val, r: &Val) -> Result<usize, String> {
        let kind = self.width(l, r)?;
        let (a, b) = (self.val(l, kind)?, self.val(r, kind)?);
        if op.compare().is_some() {
            return Ok(self.two(op, Kind::Bool, a, b));
        }
        use BinOp::*;
        match (kind, op) {
            (Kind::Bool, And) => Ok(self.both(a, b)),
            (Kind::Bool, Or) => Ok(self.either(a, b)),
            (Kind::Bool, Implies) => {
                let not = self.make(kind, |to| Step::Unary(Alone::Not, to, a));
                Ok(self.either(not, b))
            }
            (Kind::Float32, Add | Sub | Mul | Div)
            | (Kind::Int(_), Add | Sub | Mul | Div | Rem | BitAnd | BitOr | BitXor | Shl | Shr) => {
                Ok(self.two(op, kind, a, b))
            }
            (Kind::Bool, _) => Err(format!("`{op:?}` on `Bool`")),
            (Kind::Float32, _) => Err(format!("`{op:?}` on a `Float32`")),
            (Kind::Int(_), _) => Err(format!("`{op:?}` on an integer")),
            (Kind::Many(..), _) => Err(format!("`{op:?}` on a fixed array")),
        }
    }

    /// Reads `ss` and returns whether control leaves their end.
    fn stmts(&mut self, ss: &'b [St]) -> Result<bool, String> {
        for s in ss {
            if !self.stmt(s)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn stmt(&mut self, s: &'b St) -> Result<bool, String> {
        if let (Some(at), Some(line)) = (self.w.path.last_mut(), verdict::line_of(s, self.body)) {
            at.line = line;
        }
        match s {
            St::Let(n, rhs) => {
                let borrowed = match rhs {
                    Rhs::Val(Val::Name(from)) => self.whole(&Place::Name(*from)),
                    Rhs::Read(p) => self.whole(p),
                    _ => None,
                };
                // Only a borrow has an array. Any other name has values of its own.
                // A fixed array is copied where it is none.
                let info = &self.body.names[n.index()];
                let types = self.w.world.ownership.proto.types();
                let fixed = |(_, t): &(_, Type)| verdict::fixed(t, types).is_some();
                let copies = !info.borrow && verdict::leaves(&info.ty, types).iter().any(fixed);
                if let Some(whole) = borrowed.filter(|held| !copies && held.values().is_none()) {
                    self.held[n.index()] = Some(whole);
                    return Ok(true);
                }
                let ty = &self.body.names[n.index()].ty;
                let from = match rhs {
                    // The literal names no type argument, and what it is bound to has them.
                    Rhs::Make(Ctor::Record(_, fields), vs) => self.record(ty, fields, vs)?,
                    Rhs::Make(Ctor::Array, vs) => self.items(ty, vs)?,
                    Rhs::Call {
                        callee,
                        kind: Callee::Ctor,
                        args,
                        ..
                    } => self.case(ty, callee, args)?,
                    Rhs::Val(v @ Val::Name(_)) => self.vals(v, ty)?,
                    Rhs::Read(p) => {
                        let vs = self.read(p)?;
                        self.fit(vs, &self.place_type(p)?, ty)?
                    }
                    rhs => self.rhs(rhs)?,
                };
                self.share(*n)?;
                self.fill(&Place::Name(*n), from)?;
            }
            St::Store {
                place: place @ Place::Name(n),
                value,
                ..
            } => {
                let from = self.vals(value, &self.body.names[n.index()].ty)?;
                self.fill(place, from)?;
            }
            St::Store { place, value, .. } => self.write(place, value)?,
            St::Check(c) if c.runs() => self.check(c)?,
            // A kernel's names own no heap.
            St::Drop(..) | St::Row { .. } | St::Check(_) => {}
            // The trap after it fails the run, and the host prints the message.
            St::Do {
                rhs: Rhs::Call { callee, args, .. },
                ..
            } if vyrn_frontend::ast::is_panic(callee) => self.says = Some(self.panics(args)),
            St::Do {
                rhs: Rhs::Call { callee, .. },
                ..
            } if lanes::claims(callee) => {}
            St::Do { rhs, .. } => {
                if !self.w.erased.erases(self.w.world, s) {
                    self.rhs(rhs)?;
                }
            }
            St::Block { body, .. } => return self.stmts(body),
            St::If {
                cond, then, els, ..
            } => {
                let holds = self.val(cond, Kind::Bool)?;
                let (then, a) = self.block(|f| f.stmts(then))?;
                let (other, b) = self.block(|f| f.stmts(els))?;
                self.row(Step::If(holds, then, other));
                return Ok(a || b);
            }
            St::Loop { lanes: Some(l), .. } if self.splits => self.inner(*l)?,
            St::Loop { body, .. } => {
                self.loops.push(false);
                let (rows, _) = self.block(|f| f.stmts(body))?;
                self.row(Step::Loop(rows));
                return Ok(self.loops.pop() == Some(true));
            }
            St::Break { .. } => {
                *self.loops.last_mut().ok_or("a `break` outside a loop")? = true;
                self.row(Step::Break);
                return Ok(false);
            }
            St::Continue { .. } => {
                self.row(Step::Continue);
                return Ok(false);
            }
            St::Return { value: Some(v), .. } => {
                let ty = self.answers.clone();
                let mut vs = self.vals(v, &ty)?;
                if self.host {
                    vs = self.packed(vs, &ty)?;
                }
                self.row(Step::Return(vs));
                return Ok(false);
            }
            St::Return { value: None, .. } => {
                self.row(Step::Return(Vec::new()));
                return Ok(false);
            }
            St::Switch { on, arms, .. } => return self.switch(on, arms),
            St::Trap => {
                let says = (self.says.take()).unwrap_or_else(|| Says::new(self.stopped()));
                self.row(Step::Fail(says));
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Gives the name `n` an array of the function's own for each fixed array in it that turns of a
    /// loop change.
    fn share(&mut self, n: Name) -> Result<(), String> {
        if self.held[n.index()].is_some() || !self.shares.iter().any(|at| at.0 == n) {
            return Ok(());
        }
        let ty = &self.body.names[n.index()].ty;
        let mut held = Vec::new();
        for (path, leaf) in verdict::leaves(ty, self.w.world.ownership.proto.types()) {
            let fixed = self.w.fixed(&leaf);
            if let Some((elem, n)) = fixed.filter(|_| self.shares.contains(&(n, path.clone()))) {
                let element = self.w.element_of(&elem)?;
                self.f.shared.push((element.clone(), n));
                held.push((path, Held::Array(self.arrays.len())));
                self.arrays.push(Array {
                    element,
                    written: true,
                    total: None,
                });
                continue;
            }
            for inside in self.w.leaves(&leaf) {
                let kind = self.w.kind_of(&inside)?;
                let v = Held::Value(self.value(kind, false));
                held.push(([&path[..], &inside.path].concat(), v));
            }
        }
        self.held[n.index()] = Some(Held::of(held));
        Ok(())
    }

    /// Whether array `a` is one of the function's own.
    fn owns(&self, a: usize) -> bool {
        a >= self.arrays.len() - self.f.shared.len()
    }

    /// Sets `place`, which a name holds whole, to `from`, its leaves.
    fn fill(&mut self, place: &Place, from: Vec<usize>) -> Result<(), String> {
        if let Place::Name(n) = place {
            if self.held[n.index()].is_none() {
                self.vars(*n)?;
            }
        }
        let held = self.whole(place).ok_or("a store into no array it holds")?;
        if let Some(to) = held.values() {
            return self.set(&to, &from);
        }
        let ty = self.place_type(place)?;
        let mut from = from.into_iter();
        for (path, leaf) in verdict::leaves(&ty, self.w.world.ownership.proto.types()) {
            let many = self.w.leaves(&leaf).len();
            let from: Vec<usize> = from.by_ref().take(many).collect();
            match (below(&held, &path), self.w.fixed(&leaf)) {
                (Some(Held::Array(a)), Some((elem, n))) if self.owns(a) => {
                    let n = self.number(PLAIN, n.into());
                    self.turns(self.body, &[(a, None)], &from, n, |f, from, k| {
                        let one = f.get(&Site::Held(from.to_vec(), Some(k)), &elem)?;
                        f.put(&Site::Element(0, k, Vec::new()), &elem, one)
                    })?;
                }
                (Some(held), _) => {
                    let to = held.values();
                    self.set(
                        &to.ok_or("a store of a whole array from outside it")?,
                        &from,
                    )?;
                }
                (None, _) => return Err("a field nothing fills".into()),
            }
        }
        Ok(())
    }

    /// Runs the loop whose turns are `lanes`.
    fn inner(&mut self, lanes: Lanes) -> Result<(), String> {
        let out = outline(self.body, lanes)?;
        let (mut arrays, mut values) = (Vec::new(), Vec::new());
        // What each parameter of the loop's body is there, by the numbers of `arrays` and `values`.
        let mut given = Vec::new();
        for (n, at) in &out.paths {
            let ty = &self.body.names[n.index()].ty;
            if [lanes.counter, lanes.count].contains(n) || self.w.text(ty) {
                continue;
            }
            if self.held[n.index()].is_none() {
                self.vars(*n)?;
            }
            let held = self.held[n.index()].clone().ok_or("a name nothing binds")?;
            let leaves = match held {
                Held::Record(leaves) => leaves,
                one => vec![(Vec::new(), one)],
            };
            let mut inside = Vec::new();
            for (path, leaf) in leaves {
                let leaf = match leaf {
                    Held::Array(a) => {
                        let whole = (at.0, [&at.1[..], &path].concat());
                        let part = out.parts.iter().find(|p| p.written && p.array == whole);
                        arrays.push((a, part.and_then(|p| p.total)));
                        Held::Array(arrays.len() - 1)
                    }
                    Held::Value(v) => {
                        values.push(v);
                        Held::Value(values.len() - 1)
                    }
                    Held::Record(_) => return Err("a record in a leaf".into()),
                };
                inside.push((path, leaf));
            }
            given.push((*n, Held::of(inside)));
        }
        let count = self.var(lanes.count)?;
        self.turns(&out.body, &arrays, &values, count, |f, values, turn| {
            for (n, mut held) in given {
                match &mut held {
                    Held::Value(v) => *v = values[*v],
                    Held::Array(_) => {}
                    Held::Record(leaves) => {
                        for (_, leaf) in leaves {
                            if let Held::Value(v) = leaf {
                                *v = values[*v];
                            }
                        }
                    }
                }
                f.held[n.index()] = Some(held);
            }
            let one = f.number(PLAIN, 1);
            let past = f.two(BinOp::Add, PLAIN, turn, one);
            f.held[lanes.counter.index()] = Some(Held::Value(turn));
            f.held[lanes.count.index()] = Some(Held::Value(past));
            f.stmts(&out.body.stmts).map(drop)
        })
    }

    /// Runs `write` for each turn below `count`, in a function that takes `arrays`, each with what
    /// joins two turns' updates of an element, and `values`. It gets the values there, and the turn.
    fn turns<'c>(
        &mut self,
        body: &'c Body,
        arrays: &[(usize, Option<BinOp>)],
        values: &[usize],
        count: usize,
        write: impl FnOnce(&mut Frame<'_, 'p, 'c>, &[usize], usize) -> Result<(), String>,
    ) -> Result<(), String> {
        let at = self.w.out.len();
        self.w.out.push(Func {
            name: "the inner `parallel` loop".into(),
            file: body.file.as_deref().map(str::to_string),
            ..Func::default()
        });
        let of = |(a, total): &(usize, Option<BinOp>)| Array {
            total: self.arrays[*a].total.or(*total),
            ..self.arrays[*a].clone()
        };
        let mut f = Frame {
            f: self.w.out[at].clone(),
            held: vec![None; body.names.len()],
            arrays: arrays.iter().map(of).collect(),
            loops: Vec::new(),
            says: None,
            answers: Type::Unit,
            host: false,
            splits: false,
            shares: Vec::new(),
            body,
            w: self.w,
        };
        for a in &f.arrays {
            f.f.params.push(Param::Array {
                element: a.element.clone(),
                written: a.written,
            });
        }
        let mut given = Vec::new();
        for kind in values.iter().map(|v| self.f.values[*v].0).chain([PLAIN]) {
            let v = f.value(kind, false);
            f.f.params.push(Param::Value(v));
            given.push(v);
        }
        let turn = given.pop().ok_or("a turn with no number")?;
        write(&mut f, &given, turn)?;
        let made = f.f;
        self.w.out[at] = made;
        let args = arrays.iter().map(|(a, _)| *a).chain(values.iter().copied());
        self.row(Step::ParallelCall(at, count, args.collect()));
        Ok(())
    }

    /// Runs the first of `arms` whose test holds of `on`, and returns whether control leaves its
    /// end. One of them does, so the last is not asked.
    fn switch(&mut self, on: &'b Val, arms: &'b [Arm]) -> Result<bool, String> {
        let Some((arm, rest)) = arms.split_first() else {
            return Ok(true);
        };
        let Val::Name(n) = on else {
            return Err("a `match` of a literal".into());
        };
        let union = self.body.names[n.index()].ty.clone();
        let holds = match arm.test {
            _ if rest.is_empty() => None,
            Test::Else => None,
            Test::Holds(n) => Some(self.val(&Val::Name(n), Kind::Bool)?),
            Test::Tag(k) => {
                let case = *self.vars(*n)?.first().ok_or("a `match` of no union")?;
                let k = self.number(PLAIN, k as i64);
                Some(self.two(BinOp::Eq, Kind::Bool, case, k))
            }
        };
        let Some(holds) = holds else {
            return self.arm(*n, &union, arm);
        };
        let (then, a) = self.block(|f| f.arm(*n, &union, arm))?;
        let (other, b) = self.block(|f| f.switch(on, rest))?;
        self.row(Step::If(holds, then, other));
        Ok(a || b)
    }

    /// Runs `arm`, which binds the payloads of the case of `on` it is for.
    fn arm(&mut self, on: Name, union: &Type, arm: &'b Arm) -> Result<bool, String> {
        let read = arm.reads(&Val::Name(on)).len();
        if let (Test::Tag(k), [_, ..]) = (&arm.test, arm.binds.as_slice()) {
            let cases = self.w.cases(union).ok_or("a `match` of no union")?;
            let case = cases
                .get(*k as usize)
                .ok_or("a case its union does not have")?;
            self.vars(on)?;
            for (i, n) in arm.binds.iter().enumerate() {
                let (Some(held), Some(ty)) = (&self.held[on.index()], case.payload.get(i)) else {
                    continue;
                };
                if *ty == Type::Unit {
                    continue;
                }
                let held = held.field(&payload(&case.name, i));
                let vs = held
                    .and_then(|h| h.values())
                    .ok_or("a payload no kernel holds")?;
                let from = self.fit(vs, ty, &self.body.names[n.index()].ty)?;
                let to = self.vars(*n)?;
                self.set(&to, &from)?;
            }
        }
        self.stmts(&arm.body[read..])
    }
}

/// The record `name` of `fields`.
pub(crate) fn record(name: &str, fields: Vec<(&str, Expr)>) -> Expr {
    Expr::StructLit {
        id: Id::NEW,
        alias: None,
        name: name.to_string(),
        fields: (fields.into_iter())
            .map(|(n, e)| (n.to_string(), e))
            .collect(),
        line: 0,
    }
}

pub(crate) fn list(elems: impl Iterator<Item = Expr>) -> Expr {
    Expr::ArrayLit {
        id: Id::NEW,
        elems: elems.collect(),
        line: 0,
    }
}

fn at(n: usize) -> Expr {
    Expr::int(n as i64)
}

/// The numbers `ns`.
fn all(ns: &[usize]) -> Expr {
    list(ns.iter().map(|n| at(*n)))
}

fn maybe(v: Option<Expr>) -> Expr {
    let option = vyrn_frontend::sums::option();
    match v {
        Some(v) => Expr::call(option.success(), vec![v], 0),
        None => Expr::var(option.failure(), 0),
    }
}

impl Element {
    fn lit(&self) -> Expr {
        let part = |p: &Part| {
            record(
                "Part",
                vec![("kind", p.kind.lit()), ("at", Expr::int(p.at.into()))],
            )
        };
        record(
            "Layout",
            vec![
                ("parts", list(self.parts.iter().map(part))),
                ("size", Expr::int(self.size.into())),
            ],
        )
    }
}

impl Kind {
    fn lit(self) -> Expr {
        match self {
            Kind::Int(n) => record(
                "IntKind",
                vec![
                    ("bits", Expr::int(n.bits.into())),
                    ("signed", Expr::Bool(n.signed, Id::NEW)),
                ],
            ),
            Kind::Float32 => record("Float32Kind", vec![]),
            Kind::Bool => record("BoolKind", vec![]),
            Kind::Many(..) => self.one().0.lit(),
        }
    }

    /// Its `many` beside [`Kind::lit`].
    fn lengths(self) -> Expr {
        maybe(self.one().1.map(|n| Expr::int(n.into())))
    }
}

/// The operation `op` as `std/generator/checked-code` names it.
fn operation(op: BinOp) -> Expr {
    let name = match op {
        BinOp::Add => "Plus",
        BinOp::Sub => "Minus",
        BinOp::Mul => "Times",
        BinOp::Div => "Quotient",
        BinOp::Rem => "Remainder",
        BinOp::BitAnd | BinOp::And => "And",
        BinOp::BitOr | BinOp::Or => "Or",
        BinOp::BitXor => "Xor",
        BinOp::Shl => "ShiftLeft",
        BinOp::Shr => "ShiftRight",
        BinOp::Eq => "Equal",
        BinOp::NotEq => "Unequal",
        BinOp::Lt => "Less",
        BinOp::LtEq => "LessEqual",
        op => unreachable!("[`Frame::binary`] writes no `{op:?}`"),
    };
    record(name, vec![])
}

fn block(rows: &[Row]) -> Expr {
    list(rows.iter().map(|r| {
        let does = r.does.lit();
        record("Row", vec![("line", at(r.line)), ("does", does)])
    }))
}

impl Step {
    fn lit(&self) -> Expr {
        match self {
            Step::Const(to, bits) => {
                record("Const", vec![("to", at(*to)), ("bits", Expr::int(*bits))])
            }
            Step::Unary(op, to, a) => {
                let op = record(&format!("{op:?}"), vec![]);
                record("Unary", vec![("op", op), ("to", at(*to)), ("a", at(*a))])
            }
            Step::Binary(op, to, a, b) => record(
                "Binary",
                vec![
                    ("op", operation(*op)),
                    ("to", at(*to)),
                    ("a", at(*a)),
                    ("b", at(*b)),
                ],
            ),
            Step::Convert(to, a) => record("Convert", vec![("to", at(*to)), ("a", at(*a))]),
            Step::Bits(to, a) => record("Bits", vec![("to", at(*to)), ("a", at(*a))]),
            Step::Length(to, a) => record("Count", vec![("to", at(*to)), ("array", at(*a))]),
            Step::Load(to, a, i, part) => record(
                "Load",
                vec![
                    ("to", at(*to)),
                    ("array", at(*a)),
                    ("at", at(*i)),
                    ("part", at(*part)),
                ],
            ),
            Step::Store(a, i, part, v) => record(
                "Store",
                vec![
                    ("array", at(*a)),
                    ("at", at(*i)),
                    ("part", at(*part)),
                    ("value", at(*v)),
                ],
            ),
            Step::Join(op, a, i, v) => record(
                "Join",
                vec![
                    ("op", operation(*op)),
                    ("array", at(*a)),
                    ("at", at(*i)),
                    ("value", at(*v)),
                ],
            ),
            Step::Set(to, a) => record("Set", vec![("to", at(*to)), ("a", at(*a))]),
            Step::Nth(to, a, k) => {
                record("Nth", vec![("to", at(*to)), ("of", at(*a)), ("at", at(*k))])
            }
            Step::SetNth(of, k, v) => record(
                "SetNth",
                vec![("of", at(*of)), ("at", at(*k)), ("value", at(*v))],
            ),
            Step::Call(callee, to, args) => record(
                "Call",
                vec![
                    ("callee", at(*callee)),
                    ("to", all(to)),
                    ("args", all(args)),
                ],
            ),
            Step::ParallelCall(callee, count, args) => record(
                "ParallelCall",
                vec![
                    ("callee", at(*callee)),
                    ("count", at(*count)),
                    ("args", all(args)),
                ],
            ),
            Step::If(holds, then, other) => record(
                "If",
                vec![
                    ("holds", at(*holds)),
                    ("then", block(then)),
                    ("other", block(other)),
                ],
            ),
            Step::Loop(body) => record("Cycle", vec![("body", block(body))]),
            Step::Break => record("Leave", vec![]),
            Step::Continue => record("Again", vec![]),
            Step::Return(vs) => record("Return", vec![("values", all(vs))]),
            Step::Fail(says) => record(
                "Fail",
                vec![
                    ("text", Expr::str(&says.text)),
                    ("number", maybe(says.number.map(at))),
                    ("rest", Expr::str(&says.rest)),
                ],
            ),
        }
    }
}

impl Func {
    /// The record a translator reads. Its `file` is the same on every machine for one of std, and
    /// starts with `std/` for no other: a project may have a folder of that name.
    fn lit(&self, std: Option<&str>) -> Expr {
        let shown = |file: &String| match vyrn_frontend::loader::under_std(file, std)
            || file.starts_with(['/', '.'])
        {
            true => vyrn_frontend::loader::shown_key(file, std),
            false => format!("./{}", vyrn_frontend::loader::shown_key(file, std)),
        };
        let param = |p: &Param| match p {
            Param::Value(v) => record("ByValue", vec![("value", at(*v))]),
            Param::Place(v) => record("ByPlace", vec![("value", at(*v))]),
            Param::Array { element, written } => record(
                "ByArray",
                vec![
                    ("element", element.lit()),
                    ("written", Expr::Bool(*written, Id::NEW)),
                ],
            ),
        };
        let shared = |(element, n): &(Element, u32)| {
            record(
                "OwnArray",
                vec![("element", element.lit()), ("length", at(*n as usize))],
            )
        };
        let answer = |kind: &Kind| {
            record(
                "Answer",
                vec![("kind", kind.lit()), ("many", kind.lengths())],
            )
        };
        let value = |(kind, once): &(Kind, bool)| {
            record(
                "Value",
                vec![
                    ("kind", kind.lit()),
                    ("once", Expr::Bool(*once, Id::NEW)),
                    ("many", kind.lengths()),
                ],
            )
        };
        record(
            "Func",
            vec![
                ("name", Expr::str(self.name.trim_matches('`').to_string())),
                (
                    "file",
                    Expr::str(self.file.as_ref().map(shown).unwrap_or_default()),
                ),
                ("results", list(self.results.iter().map(answer))),
                ("params", list(self.params.iter().map(param))),
                ("shared", list(self.shared.iter().map(shared))),
                ("values", list(self.values.iter().map(value))),
                ("rows", block(&self.rows)),
            ],
        )
    }
}

impl Code {
    /// The same code, for a translator the type of `given` is passed to.
    pub fn under(&self, given: Expr) -> Code {
        Code {
            given,
            ..self.clone()
        }
    }

    /// The fields of a `CheckedCode` but the build's settings.
    pub fn lit(&self) -> Vec<(String, Expr)> {
        let std = vyrn_frontend::manifest::std_root();
        let fns = list(self.fns.iter().map(|f| f.lit(std.as_deref())));
        let answer = maybe(self.answer.as_ref().map(Element::lit));
        let given = self.given.clone();
        vec![
            ("fns".into(), fns),
            ("answer".into(), answer),
            ("given".into(), given),
        ]
    }

    /// The sentence of a translator that does not answer.
    pub fn refused(&self, why: Untranslated) -> String {
        let (to, line, has) = match why {
            Untranslated::Failed { with, why } => {
                return format!("the translator `{with}` failed on {}: {why}", self.what)
            }
            Untranslated::Has { at, line, has } => (at, line, has),
        };
        let mut path = Vec::new();
        if to >= self.fns.len() || !self.reaches(0, to, &mut path) {
            return format!("a device cannot run {}: it has {has}", self.what);
        }
        // The entry of a loop only calls the loop.
        if self.fns[0].name.is_empty() && !path.is_empty() {
            path.remove(0);
        }
        let std = vyrn_frontend::manifest::std_root();
        let shown = |file: &str| vyrn_frontend::loader::shown_key(file, std.as_deref());
        let from = path.first().map_or(to, |p| p.0);
        let mut out = match &self.fns[from].file {
            Some(file) => format!("{}: ", shown(file)),
            None => String::new(),
        };
        out += &format!("a device cannot run {}: ", self.what);
        for (i, (from, line, callee)) in path.iter().enumerate() {
            let (who, f) = (if i == 0 { "it" } else { "which" }, &self.fns[*callee]);
            let of = match &f.file {
                file if *file == self.fns[*from].file => String::new(),
                Some(file) => format!(" of {}", shown(file)),
                None => " of the program".into(),
            };
            out += &format!("{who} calls {}{of} at line {line}, ", f.name);
        }
        out += if path.is_empty() {
            "it has "
        } else {
            "which has "
        };
        out += &has;
        if line > 0 {
            out += &format!(", at line {line}");
        }
        out
    }

    /// The calls from the entry to function `at`, the first that reach it: each caller, the
    /// line of its call, and the callee.
    fn reaches(&self, from: usize, to: usize, path: &mut Vec<(usize, usize, usize)>) -> bool {
        fn calls(rows: &[Row], out: &mut Vec<(usize, usize)>) {
            for r in rows {
                match &r.does {
                    Step::Call(callee, ..) | Step::ParallelCall(callee, ..) => {
                        out.push((r.line, *callee))
                    }
                    Step::If(_, a, b) => {
                        calls(a, out);
                        calls(b, out);
                    }
                    Step::Loop(body) => calls(body, out),
                    _ => {}
                }
            }
        }
        if from == to {
            return true;
        }
        let mut out = Vec::new();
        calls(&self.fns[from].rows, &mut out);
        // No function calls itself, so the walk ends.
        out.into_iter().any(|(line, callee)| {
            path.push((from, line, callee));
            self.reaches(callee, to, path) || path.pop().is_none()
        })
    }
}
