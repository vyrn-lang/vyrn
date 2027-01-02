//! The effect lattice as data.
//!
//! [`atoms`] is the table's second column and [`Effect::gen`] its last;
//! `tests/all/effects.rs` holds both equal to the table it reads. The judgment that joins a body's atoms with its callees' sets is
//! `vyrn_lower::effects`, which walks the named core. The table lives here for
//! two readers that cannot see `vyrn-lower`: the generation fence
//! (`checker::check_comptime_purity`, over the AST, for a `gen fn` no lowering
//! instantiates) and [`crate::floor`]. `vyrn-lower` re-exports every name.

/// One effect, in the table's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Effect {
    /// Heap is allocated: an owned name born of a primitive or a literal, or
    /// the allocator itself.
    Alloc,
    /// Standard input is read.
    ReadInput,
    /// Standard output or error is written.
    WriteOutput,
    /// A file is read.
    FsRead,
    /// A file is written, renamed or synced.
    FsWrite,
    /// A directory is listed.
    FsList,
    /// A path's kind, size or modification time is read.
    FsInfo,
    /// The command line is read.
    Args,
    /// An environment variable is read.
    Env,
    /// The clock is read.
    Clock,
    /// Entropy is read.
    Random,
    /// A host function imported by name is called. No atom: the
    /// caller resolves an `extern fn` declaration to it.
    Extern,
    /// A foreign function is called. No atom, as [`Effect::Extern`].
    Foreign,
    /// A stream is handed to the serving host.
    Socket,
    /// A module-state binding is read or written. No atom: the core
    /// spells it as a global place, and the body that names one carries it.
    ModuleState,
    /// The path may end in a trap.
    Trap,
    /// The compiler's own state is read; exists at generation time only.
    GenOnly,
    /// The task waits for the host, which may run other tasks meanwhile.
    Waits,
    /// An outbound request is made, and the task waits for its reply
    /// ([`Effect::set`]).
    Net,
    /// Another program is started, or a signal is waited for, and the task waits
    /// ([`Effect::set`]).
    Process,
    /// Nothing bounds how long the function runs: a loop that is no counter loop
    /// and states no measure, or a function that calls itself. No atom: the
    /// judgment finds it.
    Unbounded,
    /// Work is handed to a device, or done here where the host has none. So a target with no C
    /// library runs it too, although the device's host may call one.
    Device,
    /// What only a lane of a device may do, such as to read an array where the device holds it.
    /// A function that takes one of this effect answers for it ([`Effect::given`]).
    Lane,
}

impl Effect {
    pub const ALL: [Effect; 23] = [
        Effect::Alloc,
        Effect::ReadInput,
        Effect::WriteOutput,
        Effect::FsRead,
        Effect::FsWrite,
        Effect::FsList,
        Effect::FsInfo,
        Effect::Args,
        Effect::Env,
        Effect::Clock,
        Effect::Random,
        Effect::Extern,
        Effect::Foreign,
        Effect::Socket,
        Effect::ModuleState,
        Effect::Trap,
        Effect::GenOnly,
        Effect::Waits,
        Effect::Net,
        Effect::Process,
        Effect::Unbounded,
        Effect::Device,
        Effect::Lane,
    ];

    /// The name the table and every printout use.
    pub fn name(self) -> &'static str {
        match self {
            Effect::Alloc => "alloc",
            Effect::ReadInput => "read-input",
            Effect::WriteOutput => "write-output",
            Effect::FsRead => "fs-read",
            Effect::FsWrite => "fs-write",
            Effect::FsList => "fs-list",
            Effect::FsInfo => "fs-info",
            Effect::Args => "args",
            Effect::Env => "env",
            Effect::Clock => "clock",
            Effect::Random => "random",
            Effect::Extern => "extern",
            Effect::Foreign => "foreign",
            Effect::Socket => "socket",
            Effect::ModuleState => "module-state",
            Effect::Trap => "trap",
            Effect::GenOnly => "gen-only",
            Effect::Waits => "waits",
            Effect::Net => "net",
            Effect::Process => "process",
            Effect::Unbounded => "unbounded",
            Effect::Device => "device",
            Effect::Lane => "lane",
        }
    }

    /// The words that say a function has the effect: "`say` writes output".
    pub fn does(self) -> &'static str {
        match self {
            Effect::Alloc => "allocates",
            Effect::ReadInput => "reads standard input",
            Effect::WriteOutput => "writes output",
            Effect::FsRead => "reads a file",
            Effect::FsWrite => "writes a file",
            Effect::FsList => "lists a directory",
            Effect::FsInfo => "reads a path's kind or size",
            Effect::Args => "reads the command line",
            Effect::Env => "reads an environment variable",
            Effect::Clock => "reads the clock",
            Effect::Random => "reads entropy",
            Effect::Extern => "calls a host function",
            Effect::Foreign => "calls a function of another language",
            Effect::Socket => "opens a network socket",
            Effect::ModuleState => "uses module state",
            Effect::Trap => "may trap",
            Effect::GenOnly => "reads the compiler's state",
            Effect::Waits => "waits",
            Effect::Net => "makes an outbound request",
            Effect::Process => "runs programs or takes signals",
            Effect::Unbounded => "loops with no bound",
            Effect::Device => "may run on a device",
            Effect::Lane => "reads or writes what a device holds",
        }
    }

    /// Whether whoever takes a function with the effect, by a clause that names it, is who
    /// makes it possible. So neither that callee nor the caller has it.
    pub fn given(self) -> bool {
        self == Effect::Lane
    }

    /// The inverse of [`Effect::name`].
    pub fn parse(s: &str) -> Option<Effect> {
        Effect::ALL.into_iter().find(|e| e.name() == s)
    }

    /// The effect an `effects` clause spells `word`: the name in camel case,
    /// so `writeOutput` is `write-output`.
    pub fn of_word(word: &str) -> Option<Effect> {
        let mut name = String::new();
        for c in word.chars() {
            if c.is_ascii_uppercase() {
                name.push('-');
            }
            name.push(c.to_ascii_lowercase());
        }
        Effect::parse(&name)
    }

    /// The set an atom of this effect contributes: the effect itself, and
    /// `waits` for `net`, `serve` and `process`, whose operations are host waits.
    pub fn set(self) -> Effects {
        match self {
            Effect::Net | Effect::Socket | Effect::Process => Effects::of(self).with(Effect::Waits),
            e => Effects::of(e),
        }
    }
}

/// A set of effects. `PURE` is the bottom of the lattice; join is union.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Effects(u32);

/// Each effect is a bit of [`Effects`].
const _: () = assert!(Effect::ALL.len() <= u32::BITS as usize);

impl Effects {
    pub const PURE: Effects = Effects(0);

    pub fn of(e: Effect) -> Effects {
        Effects(1 << e as u32)
    }

    pub fn with(self, e: Effect) -> Effects {
        Effects(self.0 | Effects::of(e).0)
    }

    pub fn join(self, o: Effects) -> Effects {
        Effects(self.0 | o.0)
    }

    /// The effects in `self` that are not in `o`.
    pub fn minus(self, o: Effects) -> Effects {
        Effects(self.0 & !o.0)
    }

    pub fn has(self, e: Effect) -> bool {
        self.0 & Effects::of(e).0 != 0
    }

    pub fn is_pure(self) -> bool {
        self.0 == 0
    }

    /// The names as a refusal lists them, each in backquotes.
    pub fn quoted(self) -> String {
        if self.is_pure() {
            return format!("`{self}`");
        }
        let names: Vec<String> = self.iter().map(|e| format!("`{}`", e.name())).collect();
        names.join(", ")
    }

    pub fn iter(self) -> impl Iterator<Item = Effect> {
        Effect::ALL.into_iter().filter(move |e| self.has(*e))
    }
}

impl std::fmt::Display for Effects {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.is_pure() {
            return f.write_str("pure");
        }
        let names: Vec<&str> = self.iter().map(Effect::name).collect();
        f.write_str(&names.join(", "))
    }
}

/// The word an `effects` clause spells for no effect at all.
const PURE_WORD: &str = "pure";

/// The set an `effects` clause's `words` name. A word that names no effect is the
/// link's refusal ([`unknown_word`]) and adds nothing here.
pub fn clause(words: &[String]) -> Effects {
    (words.iter())
        .filter_map(|w| Effect::of_word(w))
        .fold(Effects::PURE, |s, e| s.join(e.set()))
}

/// The first of an `effects` clause's `words` that names no effect.
pub fn unknown_word(words: &[String]) -> Option<&String> {
    (words.iter()).find(|w| *w != PURE_WORD && Effect::of_word(w).is_none())
}

/// The atoms that are no builtin: `(callee name, effect)`. Every builtin's
/// atom is its row's [`crate::prelude::Builtin::effect`]; [`atoms`] is the
/// table's second column. A callee that is neither an atom nor a user function
/// is pure.
///
/// `extern` has no row: whoever builds the call graph resolves an `extern fn`
/// declaration and asks [`declared`].
const RUNTIME_ATOMS: &[(&str, Effect)] = &[
    ("runtime$malloc", Effect::Alloc),
    ("runtime$trap", Effect::Trap),
];

/// Every atom and its effect.
pub fn atoms() -> impl Iterator<Item = (&'static str, Effect)> {
    crate::prelude::builtins()
        .iter()
        .filter_map(|b| Some((b.name, b.effect?)))
        .chain(RUNTIME_ATOMS.iter().copied())
}

/// Returns the effects a call to the bodyless declaration `f` has: an
/// intrinsic's `effects` clause, or `extern` for a host import. `None` for a
/// function with a body.
pub fn declared(f: &crate::ast::Function) -> Option<Effects> {
    if f.is_extern {
        return Some(match f.foreign {
            Some(_) => Effect::Foreign.set(),
            None => Effect::Extern.set(),
        });
    }
    f.is_intrinsic.then(|| clause(&f.effects))
}

/// Returns the effect of the atom `name`.
pub fn atom(name: &str) -> Option<Effect> {
    match crate::prelude::builtin(name) {
        Some(b) => b.effect,
        None => RUNTIME_ATOMS
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, e)| *e),
    }
}

impl Effect {
    /// The `gen` column: whether an atom of this effect may run at generation
    /// time, in the deterministic, cache-keyed generator sandbox.
    ///
    /// A generator re-runs only when its cache key changes, so an effect the key
    /// cannot name makes one build behave two ways: `print` writes to the
    /// compiler's stdout and is silent on a cache hit, a clock read differs per
    /// build, `args` is the compiler's command line, and module state holds
    /// whatever generation order left there. `alloc` and `trap` are yes because
    /// the sandbox allocates and can fail, and `gen-only` exists nowhere else.
    /// `fs-read` and `fs-list` go through the loader's resolver and are recorded
    /// as cache inputs; `fs-info` is no, because a modification time changes
    /// where the bytes the key holds do not.
    pub fn gen(self) -> bool {
        match self {
            Effect::Alloc
            | Effect::FsRead
            | Effect::FsList
            | Effect::Trap
            | Effect::GenOnly
            | Effect::Unbounded => true,
            Effect::ReadInput
            | Effect::WriteOutput
            | Effect::FsWrite
            | Effect::FsInfo
            | Effect::Args
            | Effect::Env
            | Effect::Clock
            | Effect::Random
            | Effect::Extern
            | Effect::Foreign
            | Effect::Socket
            | Effect::ModuleState
            | Effect::Waits
            | Effect::Net
            | Effect::Process
            | Effect::Device
            | Effect::Lane => false,
        }
    }
}

/// Returns why the fence refuses a call to the declared `extern fn` or `intrinsic fn`
/// `f`, for the diagnostic's "it ..." clause: it does not allow one of its [`declared`]
/// effects. It names `f` as `written`. `None` for a function with a body.
pub fn decl_refusal(
    f: &crate::ast::Function,
    written: &str,
    allows: &dyn Fn(Effect) -> bool,
) -> Option<String> {
    let e = declared(f)?.iter().find(|e| !allows(*e))?;
    Some(refusal(Some(e), written))
}

/// The "it ..." clause for a call to `name` of effect `e`. The clock and
/// entropy have their own words: a host-boundary extern is no host import.
fn refusal(e: Option<Effect>, name: &str) -> String {
    match e {
        Some(Effect::Clock) => "reads the clock".to_string(),
        Some(Effect::Random) => "reads entropy".to_string(),
        Some(Effect::Waits) => "waits".to_string(),
        Some(Effect::Net) => "makes an outbound request".to_string(),
        Some(Effect::Socket) => "opens a network socket".to_string(),
        Some(Effect::Foreign) => {
            format!(
                "calls the foreign function `{}`",
                crate::foreign::spoken(name)
            )
        }
        Some(Effect::Process) => "runs programs or takes signals".to_string(),
        Some(e @ (Effect::Device | Effect::Lane)) => e.does().to_string(),
        Some(Effect::Extern) => format!("calls the extern `{name}`"),
        // Name the word the source wrote: `@push` is the sugar's internal spelling of
        // `xs.push(..)`, and no source can lex it.
        _ => format!("calls `{}`", crate::prelude::method_surface(name)),
    }
}

/// What the effect judgment reads of one frame, before any callee is
/// resolved. `vyrn_lower::effects` walks a frame into one and joins them; the
/// editor's judgment memo keeps a served body's, since no build of it runs.
#[derive(Debug, Clone, PartialEq)]
pub struct Walked {
    /// The frame's name, which keys a lambda frame by its line.
    pub name: crate::ast::Name,
    /// The atoms of the frame's own statements, calls and module state left out.
    pub own: Effects,
    /// The globals the frame's own statements use, each with whether one stores into it. The
    /// judgment says which of them are module state and which are constants.
    pub state: Vec<(crate::ast::Name, bool)>,
    pub calls: Vec<Call>,
    /// The frames of the lambdas it builds, as offsets forward in
    /// `Body::frames` order.
    pub lambdas: Vec<usize>,
    /// The functions it gives parameters with an `effects` clause.
    pub bounds: Vec<Bound>,
    /// Its rows with rules of their own.
    pub bounded: Vec<Bounded>,
    /// What it still reads of each parameter once it may have waited. Empty for a
    /// frame that marks no `await`.
    pub held: Vec<Held>,
    /// What becomes of each function it is lent that it may keep a copy of.
    pub kept: Vec<Kept>,
    /// The values its calls lend a callee in a function, which no copy may be made of.
    pub lent: Vec<Lent>,
}

/// A parameter of a `fn` type whose function the frame may copy into a value of its own,
/// and then what the function captures with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    /// Its place among the parameters that take a function.
    pub function: usize,
    /// Whether the frame's own rows copy it.
    pub own: bool,
    /// The calls that get it.
    pub into: Vec<Handed>,
}

/// A call that gets a function its frame was lent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Handed {
    /// The call, as a place in [`Walked::calls`].
    pub call: usize,
    /// The place among the callee's parameters that take a function.
    pub function: usize,
    /// Whether a lambda that captures the function is given in its place.
    pub wrapped: bool,
}

/// A lambda given to a parameter of a `fn` type that captures a value with a release and
/// no copy.
#[derive(Debug, Clone, PartialEq)]
pub struct Lent {
    /// The call, as a place in [`Walked::calls`].
    pub call: usize,
    /// The place among the callee's parameters that take a function.
    pub function: usize,
    pub ty: crate::ast::Type,
}

/// What a frame still reads of one parameter once it may have waited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    /// Whether the parameter takes a function, which a call row lists apart from its
    /// other arguments ([`Slot`]).
    pub function: bool,
    /// Whether the frame's own rows read it then.
    pub late: bool,
    /// The calls that get it before the first wait and may wait, as places in
    /// [`Walked::calls`], each with where it stands among the call's arguments.
    pub into: Vec<(usize, Slot)>,
}

/// Where an argument stands among the parameters of its callee.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    /// At the parameter of this index.
    At(usize),
    /// At the parameter of this index among those that take no function.
    Value(usize),
    /// At the parameter of this index among those that take one.
    Function(usize),
}

/// Which rows a [`Bounded`] is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rows {
    /// One turn of a loop whose turns may run at once.
    Turn,
    /// One turn of such a loop that the program waits for, so a device may run it.
    Lane,
    /// A region with an `else`.
    Else,
}

impl Rows {
    /// The most the rows may do. A region with an `else` may also read what reading leaves as
    /// it is, and use a device, whose results are arrays of the region.
    pub fn most(self) -> Effects {
        let turn = [Effect::Alloc, Effect::Trap, Effect::Unbounded];
        let reads = [
            Effect::FsRead,
            Effect::FsList,
            Effect::FsInfo,
            Effect::Args,
            Effect::Env,
            Effect::Clock,
            Effect::Random,
            Effect::Device,
        ];
        let reads = reads.into_iter().filter(|_| self == Rows::Else);
        let lane = (self == Rows::Lane).then_some(Effect::Lane);
        turn.into_iter()
            .chain(reads)
            .chain(lane)
            .fold(Effects::PURE, Effects::with)
    }
}

/// What some rows of a frame do that may do less than the frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Bounded {
    pub rows: Rows,
    pub line: usize,
    /// The atoms of the rows' own statements, calls left out.
    pub own: Effects,
    /// The globals the rows use that they may not use as module state.
    pub state: Vec<crate::ast::Name>,
    /// The calls the rows make, as places in [`Walked::calls`].
    pub calls: Vec<usize>,
}

/// One function given to a parameter whose `effects` clause bounds it.
#[derive(Debug, Clone, PartialEq)]
pub struct Bound {
    pub callee: crate::ast::Name,
    pub param: crate::ast::Name,
    pub line: usize,
    /// The most the parameter lets the function do.
    pub most: Effects,
    pub given: Given,
}

/// The function a [`Bound`] holds.
#[derive(Debug, Clone, PartialEq)]
pub enum Given {
    /// A declared function, by name.
    Fn(crate::ast::Name),
    /// A lambda of the frame, by its own frame's name.
    Lambda(crate::ast::Name),
    /// A value of this function type.
    Value(crate::ast::Type),
    /// The frame's own parameter with an `effects` clause, which bounds it.
    Within(Effects),
}

/// One call a frame makes.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub callee: crate::ast::Name,
    /// The instance of a generic callee that the call runs: whether it waits is the
    /// instance's own. `None` for a call of a function that is not generic or writes no `await`.
    pub instance: Option<crate::ast::Name>,
    /// The type of the function value the call runs through; `None` for a
    /// call by name.
    pub through: Option<crate::ast::Type>,
    /// The bound on a value that an `effects` clause states.
    pub most: Option<Effects>,
    pub line: usize,
    /// Whether the call binds an owned result, which is the frame's own
    /// allocation when the callee is no user body.
    pub born: bool,
    /// Whether a marked call passes a function value, which the callee may
    /// call; `false` on a call with no mark.
    pub passes: bool,
    pub mark: Mark,
    /// The globals the call is given as `modify`, whole or a part.
    pub lends: Vec<crate::ast::Name>,
    /// Set where the call is the declared release or copy of a name, which runs
    /// where the name is released or copied.
    pub part: Option<Part>,
}

/// What a [`Call`] of a declared release or copy runs on.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    /// Which of the two it is.
    pub walk: crate::declared::Walk,
    /// Whether the name is a capture of the frame, a lambda's: the release or
    /// the copy of the function value the lambda makes calls it too.
    pub captured: bool,
    /// The type of the function value the part lies in. The call is made only
    /// where a function of that type captures what it runs on.
    pub value: Option<crate::ast::Type>,
}

/// How the source marked a [`Call`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// No `await`.
    None,
    /// `await` before the call.
    Await,
    /// `await` before a call that waits or not by the type a type parameter
    /// stands for: a member of its bound.
    AwaitBound,
    /// `fork` before the call: it starts a task and does not wait.
    Fork,
}

impl Mark {
    /// Whether the source wrote `await`.
    pub fn awaits(self) -> bool {
        matches!(self, Mark::Await | Mark::AwaitBound)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_atom_names_one_effect_once() {
        for (n, _) in RUNTIME_ATOMS {
            assert!(crate::prelude::builtin(n).is_none(), "`{n}` is a builtin");
        }
        for e in Effect::ALL {
            assert_eq!(Effect::parse(e.name()), Some(e));
        }
    }

    #[test]
    fn the_set_prints_in_table_order() {
        let s = Effects::of(Effect::Trap).with(Effect::Alloc);
        assert_eq!(s.to_string(), "alloc, trap");
        assert_eq!(Effects::PURE.to_string(), "pure");
        assert_eq!(
            s.minus(Effects::of(Effect::Alloc)),
            Effects::of(Effect::Trap)
        );
    }

    /// The fence reads declarations alone, so no builtin may have an effect it refuses.
    #[test]
    fn a_generator_may_call_every_atom() {
        let refused: Vec<_> = atoms().filter(|(_, e)| !e.gen()).collect();
        assert!(refused.is_empty(), "{refused:?}");
    }
}
