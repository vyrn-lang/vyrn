//! The rules the compiler states, one row each: the rule, the holes its
//! sentence names, the sentence, and the fixes `vyrn fix` reads under it. The
//! lexer, parser, loader and checker state the first rows; the ownership and
//! typed judgments in `vyrn-lower` state the rows after them. A
//! [`Diagnostic`](crate::diagnostics::Diagnostic) built from a [`Rule`]
//! carries it, and its message is [`Rule::render`].

use crate::ast::{Speech, Spellings, Type};
use crate::diagnostics::menu;

const HINT: &str = "generators run at compile time: they may not use `extern`, \
                    module state, `print`, `writeFile`, `readLine`, `args`, \
                    the clock, or entropy";

/// A row as it is written: its sentence and its fixes name each hole as
/// `{hole}`.
pub struct Row {
    pub name: &'static str,
    pub says: &'static str,
    pub fixes: &'static [&'static str],
}

macro_rules! rules {
    ($($rule:ident { $($hole:ident),* } $text:literal $(fix $fix:literal)*;)*) => {
        /// A rule the compiler states, with each hole's value.
        #[derive(Debug, Clone)]
        pub enum Rule {
            $($rule { $($hole: Hole),* },)*
        }

        impl Rule {
            /// Every row, in file order.
            pub const ROWS: &'static [Row] = &[$(Row {
                name: stringify!($rule),
                says: $text,
                fixes: &[$($fix),*],
            }),*];

            /// Returns the row's name.
            pub fn name(&self) -> &'static str {
                match self {
                    $(Rule::$rule { .. } => stringify!($rule),)*
                }
            }

            /// Builds the row named `row` with each hole's text from `text`, or
            /// `None` for an unknown row or a hole `text` cannot fill. The
            /// `syntaxgate` test renders a grammar's refusals with it.
            pub fn from_text(row: &str, text: impl Fn(&str) -> Option<String>) -> Option<Rule> {
                match row {
                    $(stringify!($rule) => Some(Rule::$rule {
                        $($hole: Hole::Text(text(stringify!($hole))?)),*
                    }),)*
                    _ => None,
                }
            }

            /// The types its holes hold, in the row's order.
            #[allow(unused_mut)]
            pub fn types(&self) -> Vec<&Type> {
                let mut types = Vec::new();
                match self {
                    $(Rule::$rule { $($hole),* } => {
                        $(if let Hole::Type(t) = $hole {
                            types.push(t);
                        })*
                    })*
                }
                types
            }

            /// Renders the sentence by linked names, then one fix line per way
            /// out.
            pub fn render(&self) -> String {
                self.render_in(&Spellings::default().speech(None))
            }

            /// Renders the sentence as `speech` spells it, then one fix line
            /// per way out.
            // A rule without holes reads no speech.
            #[allow(unused_variables)]
            pub fn render_in(&self, speech: &Speech) -> String {
                match self {
                    $(Rule::$rule { $($hole),* } => {
                        let speech = Hole::sentence(speech, &[$($hole),*]);
                        $(let $hole = $hole.said(&speech);)*
                        menu(format!($text), Vec::<String>::from([$(format!($fix)),*]))
                    })*
                }
            }
        }
    };
}

/// A rule hole's value. A type and a declaration keep their linked names
/// until the sentence renders, which spells them ([`Speech`]). `Parts` is one
/// quoted form made of several, such as an impl head.
#[derive(Debug, Clone)]
pub enum Hole {
    Text(String),
    Type(Type),
    Decl(String),
    Parts(Vec<Hole>),
    /// A sentence inside a sentence.
    Rule(Box<Rule>),
}

/// A declaration's linked name, to fill a rule hole ([`Hole::Decl`]).
pub struct DeclName<'a>(pub &'a str);

impl Hole {
    fn sentence<'a>(speech: &Speech<'a>, holes: &[&Hole]) -> Speech<'a> {
        fn collect<'h>(h: &'h Hole, types: &mut Vec<&'h Type>, names: &mut Vec<&'h str>) {
            match h {
                Hole::Text(_) | Hole::Rule(_) => {}
                Hole::Type(t) => types.push(t),
                Hole::Decl(n) => names.push(n.as_str()),
                Hole::Parts(ps) => ps.iter().for_each(|p| collect(p, types, names)),
            }
        }
        let (mut types, mut names) = (Vec::new(), Vec::new());
        for h in holes {
            collect(h, &mut types, &mut names);
        }
        speech.sentence(&types, &names)
    }

    fn said(&self, speech: &Speech) -> String {
        match self {
            Hole::Text(s) => s.clone(),
            Hole::Type(t) => speech.ty(t).to_string(),
            Hole::Decl(n) => speech.name(n),
            Hole::Parts(ps) => ps.iter().map(|p| p.said(speech)).collect(),
            Hole::Rule(r) => r.render_in(speech),
        }
    }
}

/// What fills a rule hole: text through `Display`, a [`Type`] or a
/// [`DeclName`] as itself.
pub trait IntoHole {
    fn hole(&self) -> Hole;
}

macro_rules! text_holes {
    ($($t:ty),*) => {
        $(impl IntoHole for $t {
            fn hole(&self) -> Hole {
                Hole::Text(self.to_string())
            }
        })*
    };
}
text_holes!(
    String,
    str,
    usize,
    u32,
    u64,
    i64,
    i128,
    char,
    crate::consteval::ConstVal,
    crate::artifacts::Target,
    crate::ast::Intrinsic,
    crate::ast::Kind,
    crate::ast::Name
);

impl<T: IntoHole + ?Sized> IntoHole for &T {
    fn hole(&self) -> Hole {
        (**self).hole()
    }
}

impl<T: IntoHole + ?Sized> IntoHole for Box<T> {
    fn hole(&self) -> Hole {
        (**self).hole()
    }
}

impl IntoHole for Type {
    fn hole(&self) -> Hole {
        Hole::Type(self.clone())
    }
}

impl IntoHole for Rule {
    fn hole(&self) -> Hole {
        Hole::Rule(Box::new(self.clone()))
    }
}

impl IntoHole for Hole {
    fn hole(&self) -> Hole {
        self.clone()
    }
}

impl IntoHole for crate::ast::Arg {
    fn hole(&self) -> Hole {
        match self {
            crate::ast::Arg::Type(t) => Hole::Type(t.clone()),
            a => Hole::Text(a.to_string()),
        }
    }
}

impl IntoHole for crate::ast::Bounded {
    fn hole(&self) -> Hole {
        if self.fixes.is_empty() {
            return Hole::Text(self.protocol.clone());
        }
        let mut parts = vec![Hole::Text(self.protocol.clone())];
        for (i, (a, t)) in self.fixes.iter().enumerate() {
            let open = if i == 0 { "<" } else { ", " };
            parts.push(Hole::Text(format!("{open}{a} = ")));
            parts.push(t.hole());
        }
        parts.push(Hole::Text(">".to_string()));
        Hole::Parts(parts)
    }
}

impl IntoHole for crate::ast::Bound {
    fn hole(&self) -> Hole {
        match self {
            crate::ast::Bound::Type(t) => Hole::Type(t.clone()),
            b => Hole::Text(b.to_string()),
        }
    }
}

impl IntoHole for crate::ast::Norm {
    fn hole(&self) -> Hole {
        Hole::Text(self.to_string())
    }
}

impl IntoHole for DeclName<'_> {
    fn hole(&self) -> Hole {
        Hole::Decl(self.0.to_string())
    }
}

/// Builds `Rule::$rule`. A hole is filled by the variable of its name or by
/// `hole = expr`, either through [`IntoHole`].
#[macro_export]
macro_rules! rule {
    (@hole $h:ident) => {
        $crate::rules::IntoHole::hole(&$h)
    };
    (@hole $h:ident $e:expr) => {
        $crate::rules::IntoHole::hole(&$e)
    };
    ($rule:ident $(, $h:ident $(= $e:expr)?)* $(,)?) => {
        $crate::rules::Rule::$rule { $($h: $crate::rules::rule!(@hole $h $($e)?)),* }
    };
}
pub use rule;

/// Builds the error that states `Rule::$rule` for `$stage` at `($line, $col)`.
macro_rules! refuse {
    ($stage:expr, $line:expr, $col:expr, $($rule:tt)*) => {
        $crate::diagnostics::Diagnostic::refusal($line, $col, $stage, $crate::rules::rule!($($rule)*))
    };
}
pub(crate) use refuse;

/// `$cond`, the condition that decides a refusal. `$name` is the rule row
/// it decides, with a suffix where one row has several guards. Under the
/// `guardmut` feature it also asks `guard_holds`, so `tests/guardmut.rs`
/// can disable one guard per run.
#[cfg(not(feature = "guardmut"))]
#[macro_export]
macro_rules! guard {
    ($name:ident, $cond:expr) => {
        $cond
    };
}

/// `$cond`, the condition that decides a refusal, and `guard_holds` of
/// `$name` when it holds.
#[cfg(feature = "guardmut")]
#[macro_export]
macro_rules! guard {
    ($name:ident, $cond:expr) => {
        ($cond) && $crate::rules::guard_holds(stringify!($name))
    };
}

/// Whether the guard `name`, whose condition holds, still refuses: `false`
/// when `VYRN_GUARD_MUTE` is `name`. A guard that refuses appends its name
/// to the file `VYRN_GUARD_LOG` names.
#[cfg(feature = "guardmut")]
pub fn guard_holds(name: &str) -> bool {
    use std::io::Write;
    if std::env::var("VYRN_GUARD_MUTE").is_ok_and(|m| m == name) {
        return false;
    }
    if let Some(log) = std::env::var_os("VYRN_GUARD_LOG") {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log)
            .expect("the guard log opens");
        writeln!(f, "{name}").expect("the guard log takes a line");
    }
    true
}

rules! {
    RedefinesBuiltinType { name } "cannot redefine built-in type `{name}`";
    TypeDefinedTwice { name } "type `{name}` defined twice";
    ReservedName { name } "`{name}` is a reserved name";
    FunctionDefinedTwice { name } "function `{name}` defined twice";
    FunctionIsType { name } "`{name}` is both a type and a function name";
    ImplMissesAssociatedType { protocol, ty, name }
        "`impl {protocol} for {ty}` does not bind the associated type `{name}`: \
        add `type {name} = ..` (protocol `{protocol}` declares it)";
    AssocIsConst { name, protocol, ty }
        "`{name}` of protocol `{protocol}` is a constant of `{ty}`, not a type";
    AssocIsType { name, protocol } "`{name}` of protocol `{protocol}` is a type, not a constant";
    AssocSizeType { name, ty }
        "`type {name}: {ty}` declares a constant, so it needs an integer type";
    AssocConstNotInteger { name, ty }
        "`let {name}: {ty}` in an impl must fold to an integer constant of `{ty}`";
    AssocConstType { protocol, name, want, got }
        "`let {name}` has type `{got}`, and protocol `{protocol}` declares `{want}`";
    AssocConstMissing { protocol, ty, name }
        "`impl {protocol} for {ty}` does not bind `let {name}`";
    ImplBindsUndeclaredConst { protocol, ty, name }
        "`impl {protocol} for {ty}` binds `let {name}`, which protocol `{protocol}` \
        does not declare";
    ImplBindsUndeclaredType { protocol, ty, name }
        "`impl {protocol} for {ty}` binds `type {name}`, which protocol `{protocol}` \
        does not declare";
    ImplMissesProjection { protocol, ty, want }
        "`impl {protocol} for {ty}` does not provide the projection `{want}`, \
        which protocol `{protocol}` declares: a protocol's members are \
        all required";
    ProjectionMismatchesProtocol { name, protocol, want, got }
        "projection `{name}` does not match protocol `{protocol}`: it declares \
        `{want}`, this provides `{got}`";
    ImplMissesMethod { protocol, ty, want }
        "`impl {protocol} for {ty}` does not provide `{want}`, which protocol `{protocol}` \
        declares: a protocol's methods are all required, so anything \
        holding a `T: {protocol}` may call it";
    UnionNotForwarded { protocol, ty, why }
        "`impl {protocol} for {ty}` writes no member, so each call would go to the \
        type `{ty}` holds, and {why}; write the members";
    AnyNoProtocol { p } "`any {p}` names no protocol: `any` stands before a protocol, and there is no \
        protocol `{p}`";
    AnyInUnion { p }
        "`any {p}` is no case of a union: a value of a type with an impl of `{p}` could be either"
        fix "write `any {p}` alone, and `impl {p}` for the other types";
    AnyUnfit { p, through, why }
        "`any {p}` cannot be a type: {through}{why}, and a call on an `any {p}` does not \
        know which type it holds"
        fix "take a type parameter, `<T: {p}>`, where one type at a time is enough"
        fix "declare a union of the types, `type U = A | B`, and match on it";
    AnyHolds { p, why }
        "`any {p}` cannot hold every value given to it: {why}"
        fix "return what changes from a member that takes `self` or `consume self`";
    MethodMismatchesProtocol { head, protocol, want, got }
        "`{head}` does not match protocol `{protocol}`: it declares `{want}`, this \
        provides `{got}`";
    ImplDemandsMore { head, protocol, member }
        "`{head}` demands more of an argument than `{protocol}.{member}` does: \
        an impl may read where the protocol consumes, never the reverse";
    ImplAdmitsLess { head, protocol, member, param, less }
        "`{head}` takes a `{param}` in `{member}` that may do less than \
        `{protocol}.{member}` promises its caller: its `effects` clause lacks {less}"
        fix "add the missing effects, or leave the clause out to have the protocol's";
    ImplStatesMore { head, protocol, member, more }
        "`{head}` states effects of `{member}` that `{protocol}.{member}` rules out for its \
        callers: {more}"
        fix "take them out of the clause, or leave the clause out to have the protocol's";
    ImplMethodUndeclared { head, sig, protocol, fix }
        "`{head}` provides `{sig}`, which protocol `{protocol}` does not declare: \
        dispatch knows only a protocol's own method names, so this one is \
        reachable from nowhere; {fix}";
    ImplUnknownProtocol { protocol, ty }
        "`impl {protocol} for {ty}`: there is no protocol named `{protocol}`; declare it with \
        `protocol {protocol} {{ .. }}` or import it";
    ImplLacksRequired { head, protocol, required, ty }
        "`{head}` needs `impl {required} for {ty}`: protocol `{protocol}` requires \
        `{required}`, so a `T: {protocol}` bound grants its members";
    ImplLacksTheorem { head, protocol, theorem }
        "`{head}` needs `theorem {theorem} {{ .. }}`: protocol `{protocol}` states \
        `{theorem}`, and each impl proves it of its type";
    ImplProvesUnstated { protocol, theorem }
        "protocol `{protocol}` states no theorem `{theorem}`: an impl proves only \
        the theorems its protocol states";
    ClauseBoundNotParam { name, tp }
        "`{name}`'s clause names a bound on `{tp}`, which is no type parameter of \
        `{name}`: a clause's bound is met or not at each call, by the type there";
    ClauseGuardsDiffer { name }
        "the `where` clauses of `{name}` hold under different bounds, and one function has \
        one: write the same `K: Bound =>` on each, or move a rule to a function of its own";
    ClauseBoundUnknown { name, b }
        "`{name}`'s clause holds where a type meets `{b}`, and `{b}` is no \
        protocol, so no type meets it";
    ClausePrivateField { name, field, ty }
        "`{name}` is public, and its clause names `{ty}`'s private field \
        `{field}`, which its callers cannot read: state the clause with a public \
        predicate of `{ty}`'s module, and prove there the theorems callers need";
    FieldPrivate { field, ty, verb }
        "`{ty}`'s field `{field}` is private to the module that declares \
        `{ty}`, so this module cannot {verb} it: mark the field `export`, or \
        call a function `{ty}`'s module exports";
    ImplHeadCollides { head, prev, prev_line, whole, protocol }
        "`{head}` collides with `{prev}` (line {prev_line}): a call picks an impl of `{protocol}` \
        by the type constructor, and by the operand where the protocol lets it differ, \
        and the two answer one call; write one generic impl (`{whole}`) to \
        cover every instantiation";
    ImplUnsupported { protocol, ty, why } "`impl {protocol} for {ty}` is not supported: {why}";
    NoMain {} "no `main` function found";
    MainSignature {} "`main` must have signature `fn main() -> Int64`";
    ExternTakesFn {}
        "an `extern` function may not take a `fn`-typed \
        parameter";
    GenTakesFn {} "a `gen fn` may not take a `fn`-typed parameter in v1";
    ExternReturnsFn {}
        "an `extern` function may not return a function value \
        (closures do not cross the host boundary)";
    GenReturnsFn {} "a `gen fn` may not return a function value";
    ProjectionOneReturn { name }
        "projection `{name}` must end with exactly one `return <place>`: \
        a projection is inlined at the access site, so it has one exit";
    ProjectionUsesTry { name }
        "projection `{name}` uses `?`, which returns: a projection is \
        inlined at the access site, so there is no frame to return \
        from. Check the condition and `panic` instead.";
    ProjectionReturnsValue { name }
        "projection `{name}` returns a value, not a place: a `read`/`modify` \
        result must be a field or element of `self`; a projection that \
        computes a new value is an ordinary `fn` returning `-> T`";
    OwnProjectionOfProtocol { ty, name, protocol }
        "`{ty}.{name}` is refused: `{name}` is a projection of `{protocol}`, whose syntax \
        reads it; declare it in `impl {protocol} for {ty}`";
    OptionalProjectionSugarName { name }
        "`{name}` is dispatched by sugar that consumes a place unconditionally: \
        an optional projection needs a name of its own. An index that may miss \
        returns the entry of a map it holds: `return self.m[k]`";
    OptionalProjectionReadSelf { name }
        "optional projection `{name}` must take `read self`: the hit is a \
        borrow the `if let` arm reads, and nothing writes through a miss";
    OptionalProjectionShape { name }
        "optional projection `{name}` must hold one `if <miss> {{ return None }}` \
        and end with `return Some(<place>)`: one prologue, one decision, \
        and statements after the decision run only on the hit";
    OptionalProjectionReturnsValue { name }
        "optional projection `{name}` answers `Some` of a value, not of a place: \
        the hit must be a field or element of `self`; a computed value \
        is an ordinary `fn` returning `-> Option<T>`";
    ProjectionForeignRoot { name, root }
        "projection `{name}` returns a place rooted at `{root}`, which the \
        access site does not own: a projection may only return a place \
        inside `self`, a parameter, or a prologue `let` that borrows \
        from one";
    PickedAfterCall {}
        "this call changes an element that an `if` picks, and an argument before it \
        makes a call: bind that argument to a name first";
    DuplicateBlockName { noun, name, prev }
        "duplicate {noun} name {name:?} (already declared on line {prev})";
    MapKeyFloat { key }
        "`{key}` holds a float, and a `Map` key must hash and compare by equality: `NaN != NaN`, and `+0.0 == -0.0` would hash apart";
    MapKeyNeedsEq { key }
        "`{key}` owns heap or a payload, so a `Map` compares its keys through `impl Eq for {key}`, which it lacks";
    OptionalPlaceTested { name }
        "an optional place is tested for its hit: write \
        `if let Some(x) = ..{name}(..)`; the miss is the `else` arm";
    OptionalPlaceRead { method }
        "an optional place is read where it is tested: write \
        `if let Some(x) = ..{method}(..)`, or reach for the copying \
        reader when the value must outlive the test";
    ProjectionArity { name, want, got }
        "projection `{name}` expects {want} argument(s) besides `self`, got {got}";
    ProjectionArgType { name, got, want } "projection `{name}` argument is {got}, expected {want}";
    EmptyRefinement { name }
        "no string matches the patterns of `{name}`, so no value of it exists";
    ConstFailsPredicate { cv, name, pred }
        "{cv} does not satisfy `{name}` (predicate `where {pred}` is false)";
    ConstFailsRule { cv, rule, name, pred }
        "{cv} does not satisfy `{rule}` of `{name}` (`{pred}` is false)";
    ConstUndecided { cv, name, pred }
        "consteval cannot decide whether {cv} satisfies `{name}` (predicate `where {pred}`)";
    ValueFailsPredicate { name, pred }
        "this value does not satisfy `{name}` (predicate `where {pred}` is false)";
    ValueFailsRule { rule, name, pred }
        "this value does not satisfy `{rule}` of `{name}` (`{pred}` is false)";
    InterpolationFailsPredicate { witness, name, pred }
        "\"{witness}\" (a possible value of this interpolation) \
        does not satisfy `{name}` (predicate `where {pred}` is false)";
    GenOnlyType { name } "the `{name}` type is only available during generation";
    SelfNotType {}
        "`Self` names the implementing type only in a protocol's members";
    CtorUnbounded { tp } "`{tp}<_>` needs a constructor protocol bound: the bound's impl names the hole";
    CtorNoHead { ty, tp }
        "cannot infer `{tp}`: `{ty}` is a record shape, not an application of a \
        constructor; annotate it";
    CtorArity { tp } "`{tp}` is a constructor parameter and takes exactly one type argument";
    CtorBareImpl { protocol, ty } "`impl {protocol} for {ty}` names no hole: write `{ty}<_>`";
    CtorImplHoles { protocol, ty } "`impl {protocol} for {ty}` needs exactly one `_`";
    CtorMixedProtocol { protocol, name }
        "`{name}` in constructor protocol `{protocol}` must take `self: Self<..>` or no receiver";
    StaticAmbiguous { ty, name, first, second }
        "`{ty}.{name}(..)` is ambiguous: protocols `{first}` and `{second}` both give `{ty}` a static `{name}`";
    UnknownType { n } "unknown type `{n}`";
    CaseOfSum { n, sum }
        "`{n}` is a case of `{sum}`, and a type names the whole: write `{sum}`";
    UnfixedNamed { name } "`{name}` is fixed by no parameter, so only a clause may name it";
    GenericNeedsArgs { n } "`{n}` is generic; write `{n}<...>` with type arguments";
    KindMismatch { name, i, got, want } "argument {i} of `{name}` is {got}, and the parameter is {want}";
    ConstOutOfRange { arg, ty, tp } "`{arg}` does not fit `{ty}`, the type of the constant `{tp}`";
    ConstAsType { name } "`{name}` is a constant parameter, not a type";
    ConstDivZero { arg } "`{arg}` divides by zero in this instance";
    DefaultNotTrailing { tp } "`{tp}` has no default, but an earlier parameter has one: defaults trail";
    ConstNotParam { name } "`{name}` in a constant is no constant parameter in scope";
    KindNotInteger { tp, kind }
        "`{tp}` is bounded by `{kind}`, which is no protocol and no integer type with a `where` clause";
    ConstUnequal { want, got }
        "`{got}` is not `{want}`: their normal forms differ, and a type does not read facts";
    ConstOnlyUnderArithmetic { tp, name }
        "cannot infer `{tp}` of `{name}`: it appears only under arithmetic; write it at the call";
    TypeArity { name, want, got } "`{name}` takes {want} type argument(s), got {got}";
    ValueArgNotName { name, arg }
        "`{name}` depends on the value of a name, and `{arg}` is not a name; bind it first";
    ValueArgNotRead { name, ty }
        "`{ty}` names `{name}`; a parameter's value type names a `read` or `modify` parameter \
        before it, and a result's a `read` one";
    ValueFieldUnproved { ty, why }
        "`{ty}`'s rule states a field's value type, which no build checks: {why}";
    ValueArgNotField { name, ty }
        "`{ty}` names `{name}`, and a field's value type names another field of its record";
    ValueTypePlace { name, ty }
        "`{name}` depends on a value, so `{ty}` is the whole type of a parameter, a result or a `let`";
    LetValueType { want, got }
        "the value type's rule takes a value of {want} here, and this value is {got}";
    ValueConstruct { name, form }
        "`{name}` depends on a value, so its construction writes each argument: `{form}`";
    ValueConstructKind { name }
        "`{name}` takes a value of a protocol kind, whose associated type no signature names, so \
        it has no constructor: a `let` of the type checks a value";
    FieldGrows { name, field, held, param }
        "`{name}` has no end: field `{field}` holds `{held}`, so each `{name}` holds another one \
        with a new argument in place of `{param}`";
    TypeGrows { name, held, param }
        "`{name}` has no end: it holds `{held}`, so each `{name}` holds another one with a new \
        argument in place of `{param}`";
    TransformerBaseNotRecord {} "the transformer's base must be a record type";
    TransformerFieldMissing { k } "field `{k}` is not in the transformer's base record";
    MergeTuple {}
        "`Merge` joins two records by the names of their fields, and a tuple's parts have none";
    MergeNeedsRecords {} "`Merge` requires two record types";
    PartialNeedsRecord {} "`Partial` requires a record type";
    MapKeyNeedsHashable { key }
        "`{key}` can be a `Map` key once it declares the obligation: `impl Hashable for {key}`; equal values must return equal hashes";
    MapKeyPart { key, part }
        "`{key}` can be a `Map` key once every part of it can, and `{part}` inside it has no `Hashable`";
    MapKeyType { key }
        "a `Map` key is `String`, an integer, `Bool`, a parameter bounded by `Hashable`, or a record or union with `impl Hashable`, found `{key}`";
    FnTypeTakesFn {} "a function type may not take another function value";
    DefaultMismatch { where_, vty, ty } "{where_} defaults to {vty}, but is declared `{ty}`";
    FnTypeWhere {} "a function type cannot carry a `where` predicate";
    RuleNameTaken { name, ty }
        "`{ty}` has two rules or a rule and a field named `{name}`, and a failure names one: \
        give the rule a name of its own";
    DuplicateField { field, record } "duplicate field `{field}` in record `{record}`";
    GenericRefinement { name, param }
        "`{name}` is a refinement type, so it takes no type parameter `{param}`: declare \
        one refinement type for each base";
    UnionMember { m }
        "`{m}` cannot be a member of this union: the members are declared records with different names, \
        or scalar refinement types, or unions of them";
    UnionBases { a, ab, b, bb }
        "a union's members share one base, but `{a}` is over `{ab}` and `{b}` over `{bb}`";
    RecordWhere {} "a record type cannot have a `where` clause";
    NotRecord { name } "`{name}` does not resolve to a record";
    FailureUnread { ty, failure }
        "this `{ty}` may hold a failure of type `{failure}` that nothing reads"
        fix "`?` after the call, to hand the failure to the caller"
        fix "`match` or `if let`, to handle it here"
        fix "`let _ = ..`, to ignore it";
    AnnotationKind { name }
        "`@{name}` names no record type and no `gen fn`: an annotation names an imported one";
    AnnotationLocal { name }
        "`@{name}` is declared here or by the language: an annotation names an imported record type";
    AnnotationArgs { name } "`@{name}` is a record type: write its fields as `@{name} {{ .. }}`";
    AnnotationFieldType { name, field, ty }
        "`{name}` cannot be an annotation: its field `{field}` holds `{ty}`, which has no JSON form, \
        and a generator reads an annotation by `fromJson`";
    AnnotationNotConstant { name, field }
        "field `{field}` of `@{name}` is no constant: an annotation holds literals, and options, \
        variants, arrays, maps and records of them";
    AnnotationMember { name, member, decl }
        "`@{name}` sits on `{member}`, which is no field or variant of `{decl}`";
    AnnotationGenOnMember { name }
        "`@{name}` runs a generator, so it sits on a `type` declaration alone";
    AnnotationGenSignature { name }
        "`gen fn {name}` annotates nothing: an annotation's generator takes a `TypeCode` and a \
        `ModuleInterface` first";
    AnnotationConstArgs { name }
        "`@{name}(..)` takes compile-time constants: string, integer or boolean literals";
    AnnotationWroteExport { name }
        "`@{name}` wrote an `export`: what an annotation writes takes its declaration's visibility";
    AnnotationWroteAnnotation { name }
        "`@{name}` wrote an annotation: generated code holds none, so a module generates in one round";
    AnnotationUnread { name }
        "no generator reads `@{name}`: the module that declares it exports none that reflects a \
        module, and none of its generators annotates this declaration or one that names it";
    AnnotationUnlisted { name, decl }
        "no generator reads `@{name}`: a reflection lists a module's exports, and `{decl}` is private";
    AnnotationWroteTwice { name, other, line }
        "`@{name}` writes `{other}`, which line {line} declares already";
    ValidatedBaseNotScalar { name }
        "`{name}` must have a scalar base (Int64, sized int, Float64, Bool, or String)";
    AliasLoop { name } "`{name}` names itself, so it is no type: write the type it stands for";
    AliasOfRule { name, base }
        "`{name}` names `{base}`, which has a `where` of its own: use `{base}`, or write the \
        base of `{base}` and a `where`";
    PredicateCalls { kind, name }
        "{kind} predicate for `{name}` may call only a `-> Bool` function of \
        its own module, passing its binds";
    PredicateImpure { name, chain, reason }
        "the predicate for `{name}` is not comptime-pure: it calls {chain}, which {reason}";
    PredicateNotBool { kind, name, pty } "{kind} predicate for `{name}` must be Bool, found {pty}";
    ExternParamType { func, param, ty }
        "extern fn `{func}` parameter `{param}` has type {ty}, which cannot cross \
        the JS boundary (allowed: Int64, sized ints, Float64, Float32, Bool, String, Array<UInt8>)";
    ExternReturnType { name, ret }
        "extern fn `{name}` returns {ret}, which cannot cross the JS boundary \
        (allowed: Int64, sized ints, Float64, Float32, Bool, String, Array<UInt8>, Unit)";
    GlobalUnit { name } "cannot bind module state `{name}` to a Unit value";
    ScopedState { ty }
        "`{ty}` may not be module state: it holds a `Scoped` value, which stays in the \
        scope that made it, and module state outlives every scope";
    SettingType { name, ty }
        "the setting `{name}` has type {ty}, and a build can write only a `Bool`, an \
        integer or a member with no fields of a union";
    SettingDefault { name }
        "the default of the setting `{name}` is not a constant: write `true`, `false`, an \
        integer or the name of a member with no fields";
    InitMismatch { name, declared, vty }
        "`{name}` declared {declared} but initializer is {vty}";
    RegionEscape { name }
        "cannot store a heap value into `{name}`, which \
        outlives the enclosing `region` (it would dangle when the \
        region frees). Move `{name}` inside the region, or compute a \
        non-heap result to carry out.";
    RegionConsume { arg, callee }
        "cannot hand a heap value to argument {arg} of `{callee}`, which is \
        `consume`, inside a `region`. The region frees the value at its closing brace, \
        so the callee cannot own it. Move the call out of the region, or pass a value \
        that holds no heap.";
    IntLiteralOverflow { n }
        "integer literal {n} exceeds Int64's maximum \
        (9223372036854775807); only `UInt64` can hold it: \
        annotate the binding (`let x: UInt64 = ...`)";
    InferNone {}
        "cannot infer the type of `None`; \
        add an annotation (e.g. `let x: Option<Int64> = None;`)";
    InferBinding { name } "cannot infer the type of `{name}`; add an annotation";
    ArrayLiteralNotArray { ty }
        "`[]` is an array literal, but {ty} is not an \
        array type";
    LiteralLength { ty, takes, has } "`{ty}` takes {takes} elements, and this literal has {has}";
    InferEmptyArray {}
        "cannot infer the element type of `[]`; annotate it, \
        e.g. `let a: Array<Int64> = [];`";
    ArrayElementMismatch { elem_ty, t }
        "array elements must share a type: expected {elem_ty}, found {t}";
    MapLiteralNotMap { ty } "`[:]` is a map literal, but {ty} is not a map type";
    InferEmptyMap {}
        "cannot infer the type of `[:]`; annotate it, \
        e.g. `let m: Map<String, Int64> = [:];`";
    MapLiteralKeyMismatch { key_ty, kt } "the map is keyed by {key_ty}, but this key is {kt}";
    MapValueMismatch { val_ty, vt }
        "map values must share a type: expected {val_ty}, \
        found {vt}";
    LambdaNeedsFnType {}
        "a lambda `x -> ..` needs a function type from context: \
        pass it to a `fn`-typed parameter, or write its parameter types \
        (e.g. `let f = (x: Int64) -> x * 2`)";
    GenericNeedsFnType { name }
        "`{name}` is generic, and nothing here says which types it takes: pass it to a \
        `fn`-typed parameter, or annotate the binding \
        (e.g. `let f: fn(Int64) -> Int64 = {name}`)";
    LambdaParamType { name, t, pty }
        "the lambda writes `{name}: {t}`, but the function type it is used as passes {pty}";
    RecordFailsPredicate { name, pred } "`{name} {{ .. }}` violates `where {pred}`";
    InferRecordParam { tp, name, shape }
        "cannot infer type parameter `{tp}` of `{name}`; no field \
        value determines it, so annotate the binding (e.g. `let x: {name}<{shape}> = \
        {name} {{ .. }}`)";
    TryOutsideFn {} "`?` can only be used inside a function";
    TryReturn { ret }
        "`?` needs the function to return a type that implements \
        `Fallible`, but it returns {ret}";
    TryFailureMismatch { failure, ret, rf }
        "`?` propagates the failure {failure}, but the function returns \
        {ret}, whose failure is {rf}";
    TryOperand { other } "`?` needs a type that implements `Fallible`, found {other}";
    TryUnitFailure { ret }
        "`?` propagates a failure of `Unit`, which has no value to hand on, but \
        the function returns {ret}, whose failure carries one";
    MatchScrutinee { form, sty }
        "`{form}` reads a union, a record, an integer, a Bool or a String, found {sty}";
    PatternLiteral { l, sty } "the literal {l} never matches a value of type {sty}";
    BlockArmAsValue {}
        "a `match` used as a value has single-expression arms; a block arm needs statement position";
    BlockArmOutsideFn {} "a block arm needs a function body around it";
    DefaultOperand { sty }
        "`??` works on an Option or a Result, not on {sty}: \
        `match` names the variant to fall back on";
    NotAVariant { vname, sty } "`{vname}` is not a variant of {sty}";
    AnyMatched { ty, p }
        "a pattern cannot ask which type a value of {ty} holds: any type with an impl of `{p}` \
        may be in it"
        fix "add a member to `{p}` that answers what the arms do"
        fix "declare a union of the types, `type U = A | B`, and match on it";
    VariantNotImported { vname, ty, name, module }
        "`{vname}` is a variant of `{ty}`, which this module does not import: \
        add `import {{ {name} }} from \"{module}\"`";
    MemberOfAnotherModule { vname, sty, module }
        "the `{vname}` this module names is not the one {sty} holds, which \"{module}\" \
        declares: name that one, `import {{ {vname} as .. }} from \"{module}\"`";
    PatternUnbound { name }
        "each side of `|` binds the same names: this one does not bind `{name}`, or the \
        first does not";
    TupleRule { name }
        "the parts of a tuple have no names for a rule to read: make `{name}` a record, \
        `type {name} = {{ low: Int64, high: Int64 }} where low <= high`";
    PatternNameTwice { name } "the pattern binds `{name}` twice, and a name holds one value";
    BinderIsVariant { name, ty }
        "`{name}` is a variant of {ty}, and a lone name here binds the payload: write \
        `{name}()` for the variant, or rename the binder";
    AlternativeTypes { name, a, b }
        "`{name}` is {a} in one alternative and {b} in another, and the arm has one body: \
        write an arm for each";
    PatternEmptyRange {} "this range holds no value: it ends before it starts";
    PatternUnreached {}
        "this pattern never runs: the patterns above it take every value it matches, and \
        `_` or a name does not stand for the variants a `match` leaves out";
    PatternCases { count, limit }
        "these patterns stand for {count} cases, and the limit is {limit}: write an arm for \
        each variant and tell its payloads apart in a function of their own";
    PatternOneValue { field, name, l }
        "`{field}` is {l} in every `{name}`, so a pattern does not read it: leave it out";
    PatternNoFields { name }
        "`{name}`'s fields have no names here: write its patterns in order, `{name}(x)`";
    PatternFieldTwice { field } "the pattern names the field `{field}` twice";
    PatternArity { vname, want, got }
        "variant `{vname}` has {want} payload(s), but the pattern binds {got}";
    TupleArity { ty, want, got } "{ty} has {want} parts, and the pattern names {got}";
    NotTuple { ty } "a pattern `(a, b)` takes a tuple apart, and this value is {ty}";
    IfNeedsElse {}
        "`if` used as an expression needs an `else` (every branch \
        must yield a value)";
    OtherCase { union, a, b }
        "write `{union}` as the type, which holds both {a} and {b}";
    AnyOfParam { p, t }
        "take `any {p}` here in place of `{t}`: only each call knows the type `{t}` stands for";
    AnyByImpl { p, ty } "write `impl {p} for {ty}`: a type enters `any {p}` by its impl of `{p}`";
    AnyInside { p, to }
        "build the {to} from its values: a value enters `any {p}` by itself, never inside another";
    AnyStays { p } "ask it through a member of `{p}`: an `any {p}` does not turn back into its type";
    ArmMismatch { form, rt, bty } "{form} have differing types: {rt} vs {bty}";
    ParamOperand { t, r } "cannot combine type parameter `{t}` with {r}";
    ParamTakes { t, sign, r, bound, assoc }
        "`{sign}` on a `{t}` and {r} needs the bound `{t}: {bound}<{assoc} = {r}>`";
    ParamNeedsBound { t, sign, bound } "`{sign}` on a `{t}` needs the bound `{t}: {bound}`";
    ParamLogic {} "`&&`/`||` need Bool operands";
    ParamMatch { t } "`=~` needs a String operand, not `{t}`";
    SimdIntDivide { ty }
        "`{ty}` has no `/`: no hardware has SIMD integer \
        divide, so there is no instruction to emit. Read the lanes out \
        and divide them, or use float lanes";
    ConcatOperands { l, r } "`+` concatenates two Strings, found {l} and {r}";
    ArithOperands { l, r }
        "arithmetic needs matching numeric operands, \
        found {l} and {r}";
    ArithMissing { l, r }
        "arithmetic needs matching numeric operands, \
        found {l} and {r}"
        fix "give a value to use in place of `None`: `(a ?? 0) + b`, or `m.getOrInsert(k, 0) += b` for an entry of a map";
    RangeEnds { l, r } "`a..b` counts between two integers of one type, found {l} and {r}";
    FloatRemainder { f } "no `%` on {f}; integer remainder only";
    RemainderOperands { l, r } "`%` needs matching integer operands, found {l} and {r}";
    CompareOperands { l, r }
        "comparison needs matching numeric or String operands, or a type with `impl Ord`, \
        found {l} and {r}";
    EqualityOperands { l, r }
        "`==`/`!=` needs matching scalar operands, or a type with `impl Eq`, found {l} and {r}";
    EqualityPart { op, ty, part }
        "`{op}` compares two values of {ty} by what they hold, and {part} inside them has no `Eq`";
    NeverEqual { cv, name, pred, verdict }
        "a `{name}` is never {cv} (predicate `where {pred}` is false), so this comparison is \
        always `{verdict}`";
    AnyCompared { op, ty, p, role, member }
        "`{op}` has no meaning for two values of {ty}: each may hold a value of another type, \
        and `{p}` does not say how they compare"
        fix "compare what `{p}` declares, `{member}`"
        fix "write `impl {role} for {ty}`, whose member reads both values through `{p}`"
        fix "declare a union of the types, `type U = A | B`, with an `impl {role}`, where you know \
        them all";
    LogicOperands { l, r } "`&&`/`||` needs Bool operands, found {l} and {r}";
    BitwiseMismatch { l, r }
        "bitwise operators need matching integer operands, \
        found {l} and {r}";
    BitwiseOperands { l, r } "bitwise operators need integer operands, found {l} and {r}";
    MatchOperands { l, r } "`=~` needs a String and a pattern, found {l} and {r}";
    LaneType { what, lane, t } "{what} takes {lane} lanes, found {t}";
    LaneCount { what, lanes, got } "`{what}(..)` takes {lanes} lanes, got {got}";
    LimitChoice { ty, name, part, is, want }
        "`{ty}` breaks the `where` of `{name}`: `{part}` is {is}, and it must be {want}";
    LimitBroken { ty, name, clause, read }
        "`{ty}` breaks the `where` of `{name}`, `{clause}`: {read}";
    LimitUndecided { ty, name, clause }
        "the compiler cannot decide the `where` of `{name}` for `{ty}`: `{clause}`";
    LimitWithin { ty, why } "in `{ty}`, {why}";
    LimitMixed { part }
        "`{part}` names a parameter of the type and something else: a part of the `where` \
        limits the parameters or states a rule of the fields, never both";
    LimitNotBool { part }
        "`{part}` is no condition on the type's parameters: it compares numbers, the \
        parameters that are numbers and `sizeOf<T>()`";
    LimitAlias { name }
        "`{name}` is another name for a type, so it has no `where` on its parameters: declare a \
        record, or state it on the type that `{name}` names";
    VectorLane { ty, lane }
        "`{ty}` is no vector: `{lane}` is no number, and the lanes of a vector are numbers";
    LaneRule { ty, lane }
        "`{ty}` is no vector: `{lane}` has a `where`, and a lane has none, so use the number type \
        that `{lane}` is based on";
    VectorUnsized { op }
        "nothing here gives the vector's type: write it, as in `Simd<Float32, 4>.{op}(..)`";
    LaneArity { got } "`lane` takes a vector and a lane index, got {got} argument(s)";
    LaneReceiver { other }
        "`lane` must be called on a vector or a mask \
        (e.g. `v.lane(0)`), found {other}";
    LaneIndex { max } "a lane index must be in 0..={max}";
    LaneIndexType { t } "a lane index must be an Int64, found {t}";
    ReplaceLaneArity { got }
        "`replaceLane` takes a lane index and a value \
        (it is `v.replaceLane(k, x)`), got {got} argument(s)";
    ReplaceLaneReceiver { v }
        "`replaceLane` must be called on a vector \
        (e.g. `v.replaceLane(0, x)`), found {v}";
    MaskArity { what, got }
        "`{what}` takes no arguments (it is `m.{what}()`), \
        got {got}";
    MaskReceiver { what, m }
        "`{what}` must be called on a mask \
        (e.g. `(a < b).{what}()`), found {m}";
    TotalArity { got } "`total` takes no arguments (it is `v.total()`), got {got}";
    TotalReceiver { v }
        "`total` must be called on a vector of numbers (e.g. `v.total()`), found {v}";
    SelectArity { got }
        "`select` takes the two vectors it picks lanes from \
        (it is `m.select(a, b)`), got {got} argument(s)";
    SelectReceiver { m }
        "`select` must be called on a mask (e.g. `(a < b).select(a, b)`), found {m}";
    SelectOperand { n, t } "`select` on {n} lanes takes two vectors of {n} numbers, found {t}";
    VectorOpArity { what, op, want, got } "`{what}.{op}(..)` takes {want} arguments, got {got}";
    VectorStoreTarget { what }
        "`{what}.store` needs an array binding as its first \
        argument, not an expression";
    VectorArrayType { what, op, lane, other } "`{what}.{op}` needs an Array<{lane}>, found {other}";
    VectorIndexType { i } "a vector load/store index must be an Int64, found {i}";
    VectorStoreValue { what, v } "`{what}.store` stores an {what}, found {v}";
    VectorOpType { ty, what, t } "`{ty}.{what}` takes {ty}, found {t}";
    VectorNoMethod { ty, m } "`{ty}` has no `{m}`";
    FnValueArity { name, want, got }
        "`{name}` is a function value taking {want} argument(s), got {got}";
    FnValueArgType { name, arg, pty, aty } "`{name}` argument {arg} expects {pty}, found {aty}";
    CallsLocal { name, ty } "`{name}` is a local of type {ty}, not a function"
        fix "rename the local to call the function `{name}`";
    TestOnly { name }
        "`{name}` is only available inside a `test` block: in ordinary \
        code, use a refinement type or return a `Result` to signal failure";
    TakesTwo { name, got } "`{name}` takes 2 arguments, got {got}";
    AssertEqOperands { a, b } "`assertEq` needs two equal, equatable values, found {a} and {b}";
    BlackBoxOutsideBench {}
        "`blackBox` is only available inside a `bench` or `test` block: \
        it exists to defeat the optimizer while measuring, not for ordinary code";
    TakesOne { name, got } "`{name}` takes 1 argument, got {got}";
    PanicArity { got } "`panic` takes 1 String argument, got {got}";
    PanicType { t } "`panic` needs a String, found {t}";
    GenOnly { name } "`{name}` is only available during generation";
    GenOnlyQuote {} "`vyrn\"\u{2026}\"` code quotes are only available during generation";
    QuoteSplice { t }
        "cannot splice {t} into a code quote \
        (expected String, number, Bool, Name or Code)";
    GenArity { name, want, got } "`{name}` takes {want} arguments, got {got}";
    QuoteSpliceArray {} "cannot splice an `Array<Code>` into a code quote"
        fix "join the elements with `join(xs, sep)` from `std/generator/code`";
    QuoteSpliceOption {} "cannot splice an `Option<Code>` into a code quote"
        fix "write `x ?? vyrn\"\"` for nothing in its place";
    QuoteGlued { t } "a hole glued to a word writes part of a name, so it takes a `Name`, found {t}"
        fix "make the `Name` with `name(s)`, which checks the identifier";
    RenderType { t } "`render` needs a Code value, found {t}";
    BytesArity { got } "`bytes` takes 1 argument, or 3 with a byte range, got {got}";
    BytesType { t } "`bytes` needs a String, found {t}";
    UnaryOperand { what, admits, t } "`{what}` needs {admits}, found {t}";
    BytesOffsets { n } "`bytes` needs Int64 offsets, found {n}";
    PushReceiver { other } "`push` needs an Array as its first argument, found {other}";
    PushMissing { place, other }
        "`push` needs an Array, and `{place}[..]` is {other}, because the key may be missing"
        fix "`{place}.getOrInsert(.., []).push(..)` adds the key with an empty array if it is missing";
    ArrayOpValue { op, v, elem } "`{op}` value is {v} but the array holds {elem}";
    MapKeyMismatch { key, k } "the map is keyed by {key}, but the key here is {k}";
    IndexReceiver { other } "indexing needs an Array or String, found {other}";
    IndexType { i } "`at` index must be an Int64, found {i}";
    TakesNone { name } "`{name}` takes no arguments";
    SwapRemoveArity { got } "`swapRemove` takes 1 argument (an index), got {got}";
    ArrayOpIndex { op, i } "`{op}` index must be an Int64, found {i}";
    CopyOwned { owned }
        "this copies a value of `{owned}`, which has a release and no `impl Copy`, so \
        both copies would release it"
        fix "copy the parts you need; a type's own module may declare what a copy means \
        with `impl Copy`";
    MapOpReceiver { op, other } "`{op}` needs a Map as its receiver, found {other}";
    MapOpArity { op } "`{op}` takes 1 argument (a key)";
    MapRemoveReceiver {} "`remove` needs a plain map variable as its receiver";
    ConversionArity { name, got } "`{name}` conversion takes 1 argument, got {got}";
    ConversionType { name, src } "`{name}(..)` converts a number, found {src}";
    TargetAsTypeArg { name, was, suffix }
        "`{name}` names its target as a type argument: write `{name}<{was}>({suffix})`";
    SchemaOfUnion { t }
        "`schemaOf` describes one declaration, and `{t}` is a union of several: ask it of each member";
    SchemaOfCall { name, t }
        "`{name}` cannot state the rule of `{t}`: it calls a function, and no schema keyword does";
    ContractOfArity { got } "`contractOf` takes 1 argument (a contract name), got {got}";
    ContractOfUnknown { cn }
        "`contractOf` needs a declared contract name; \
        `{cn}` is not a contract";
    ContractOfName {} "`contractOf` needs a contract name";
    NoRuleToCheck { name, t }
        "`{name}` has no rule of `{t}` to check: neither it nor a part of it states a `where`, \
        or the part is in a union of records or a type that holds itself, whose values are \
        checked where they are made";
    UnruledArg { name, got, raw } "`{name}` takes a value of `{raw}`, got {got}";
    ToJsonArity { got } "`toJson` takes 1 argument (a value), got {got}";
    ToJsonUncodable { off } "`toJson` cannot encode `{off}` (not a codable type)";
    ListType { other } "`@list` needs an Array, found {other}";
    SomePayload { aty, want } "`Some` payload is {aty} but Option<{want}> was expected";
    InferVariant { name }
        "cannot infer the type of `{name}(..)`; add an annotation \
        (e.g. `-> Result<Int64, Int64>`)";
    VariantPayload { name, aty, want_ty } "`{name}` payload is {aty} but {want_ty} was expected";
    InferParam { tp, name } "cannot infer type parameter `{tp}` of `{name}`";
    NeedsReceiver { name } "`{name}` needs a `self` receiver";
    AmbiguousBound { name, protocols, recv, first }
        "`{name}` is ambiguous: protocols {protocols} all declare it for this receiver; \
        call `{recv}::{first}.{name}(..)` to pick one";
    AmbiguousImpl { name, protocols, recv, first }
        "`{name}` is ambiguous: protocols {protocols} all implement it for this receiver; \
        call `{recv}::{first}.{name}(..)` to pick one";
    ProtocolCallUnknown { recv, protocol, name }
        "`{protocol}` is not a protocol, so `{recv}::{protocol}.{name}(..)` calls nothing";
    ProtocolLacksMethod { protocol, name } "protocol `{protocol}` declares no method `{name}`";
    BoundAssociatedType { name, proto, a, t }
        "`{name}` mentions `{proto}`'s associated type `{a}`, which \
        the bound `{t}: {proto}` leaves open: fix it, as in \
        `{t}: {proto}<{a} = Int64>`";
    BoundFixesUnknown { tp, proto, assoc }
        "the bound `{tp}: {proto}` fixes `{assoc}`, but `{proto}` declares no such associated type";
    BoundFixesTwice { tp, proto, assoc } "the bound `{tp}: {proto}` fixes `{assoc}` twice";
    CtorBoundFixes { tp, proto, assoc }
        "`{tp}` is a constructor parameter, so its bound `{proto}` cannot fix `{assoc}`";
    NotImplemented { recv, proto, name }
        "{recv} does not implement protocol `{proto}` \
        (needed for `.{name}(..)`)";
    NoImplTakes { recv, proto, name, operand }
        "no `impl {proto} for {recv}` takes {operand} \
        (needed for `.{name}(..)`)";
    LiteralAmbiguous { recv, proto, name, first, second }
        "an `impl {proto} for {recv}` by {first} and one by {second} both take this literal \
        (needed for `.{name}(..)`): bind it to a name of the type you mean, \
        `let n: {first} = ..`";
    ProjectionOnBound { name }
        "`{name}` is a projection, and a projection inlines at its \
        access site: a `<T: ..>` receiver has no body to inline, \
        so call `.{name}(..)` on a concrete type";
    UnknownFunction { name } "call to unknown function `{name}`";
    BoundUnsatisfied { shown, tp, b, concrete }
        "`{shown}` requires `{tp}: {b}`, but {concrete} does not satisfy `{b}`";
    ArgNotFn { callee, arg, vn }
        "`{callee}` argument {arg} expects a function; `{vn}` is \
        neither a lambda nor a known function";
    LambdaTuple { got, ty, names }
        "this lambda takes {got} parameters, and it is passed one tuple, {ty}: write \
        `(({names})) -> ..` to name the parts";
    LambdaArity { got, exp, want }
        "this lambda takes {got} parameter(s), but the expected \
        function type `{exp}` takes {want}";
    FnValueUnsolved { name, exp, params, first }
        "`{name}` cannot be stored as `{exp}`: nothing has solved {params} \
        here, so there is no signature to check `{name}` against. Annotate the \
        binding with a type that names `{first}`";
    GenericFnValue { name }
        "`{name}` is generic and has a parameter that is a function, is not `read` or has a \
        `where` clause, so it cannot be used as a function value";
    ExternFnValue {}
        "an `extern` function cannot be used as a function \
        value: the host boundary dispatches by name";
    GenFnCall { name }
        "`{name}` is a `gen fn`, so only a `gen fn`, a test, a bench or the `from` of an import \
        may call it; make the caller a `gen fn`";
    GenFnValue {}
        "a `gen fn` runs at generation time and cannot be \
        used as a function value";
    FnValueCapability { name, param, cap }
        "`{name}` cannot be used as a function value: it takes \
        `{param}` by `{cap}`, and a `fn` type reads every argument";
    FnValueClause { name, param }
        "`{name}` cannot be used as a function value: its parameter \
        `{param}` has a `where` clause, and a call through a `fn` value checks none";
    ClauseForm { param }
        "the `where` clause of parameter `{param}` may compare only `value`, an \
        earlier `read` parameter, the `.length`, `.byteLength` or integer field of \
        one, the `.length` of a field of one, and integer literals, of one integer \
        type, or sums and literal multiples of them over `Int64`, joined by `&&`";
    ClauseProduct { a, b }
        "a `where` clause multiplies `{a}` by `{b}`, and only a conjunct of a result \
        clause or a loop invariant of a function with a `proof` block multiplies two values";
    ClauseOwn { param }
        "the `where` clause of parameter `{param}` names `{param}`: a clause writes \
        the value it constrains as `value`";
    ClauseLater { param, name }
        "the `where` clause of parameter `{param}` names `{name}`, which is no \
        parameter declared before it";
    ClauseChanges { param, name, cap }
        "the `where` clause of parameter `{param}` reads `{name}`, a `{cap}` \
        parameter the body may change";
    ClausesClash { name, why }
        "no call of `{name}` passes its `where` clauses: {why}";
    ResultClash { name, why }
        "no return of `{name}` passes its result clause: {why}";
    TypeClash { name, why }
        "no value passes the `where` clause of `{name}`: {why}";
    ClauseEntry { name, why }
        "`{name}` may not carry a `where` clause on a parameter: {why}";
    OrderField { order, field, elem }
        "`{order}` names `{field}`, which is no field of `{elem}`";
    OrderKey { order, field, ty }
        "`{order}` orders by `{field}`, of type `{ty}`: an order's key is an integer, \
        a `Bool` or a `String`";
    OrderElem { order, elem }
        "`{order}` orders `{elem}` by its own value, and only an integer, a `Bool` \
        or a `String` has one: name the fields to order by";
    OrderThen { a, b }
        "`Then` joins two orders of one type: `{a}` and `{b}` order different types";
    OrderArity { name, want } "`{name}` takes {want}";
    OrderInstance { call, order }
        "`{call}` orders by `{order}`, and these type arguments join orders of different types";
    OrderUnwritten { call, order, caller }
        "`{call}` orders here by `{order}`, which `{caller}` does not write, so no call of \
        `{caller}` answers that it joins orders of one type: write `{order}` in `{caller}`";
    NotAnOrder { ty } "`{ty}` is no order: an order is an `Asc`, a `Desc` or a `Then`";
    FactConjunct { word }
        "`{word}` states a fact, which no run-time check decides, so it is joined to \
        its clause only by `&&`, never under `||` or `!`";
    OpaqueConjunct { clause }
        "`{clause}` is no comparison of integers, so no case of a `||` decides it: \
        join it to its clause by `&&`";
    OpaquePredicate { name, why }
        "a `where` clause calls `{name}`, {why}: a clause calls only a function that \
        takes `read` parameters and answers `Bool`";
    ImpliesForm { clause }
        "`{clause}` states an implication, which only a result clause states, as a \
        conjunct, between conjunctions of predicate calls and comparisons";
    WindowForm { clause }
        "`{clause}` compares two arrays element for element, which a clause writes \
        `all(k in 0..n, xs[from + k] == ys[k])`: `xs` and `ys` arrays or `old(..)` of \
        one, an offset `from` on one side at most, `k != i ==>` before the comparison \
        to leave slot `i` out, and integer sums that do not read `k` for `n`, `from` \
        and `i`";
    ImpliesOutside {}
        "`==>` states an implication, which only a `where` clause on a result reads";
    OpaqueImpure { name, effects }
        "a `where` clause calls `{name}`, whose effects are `{effects}`: a clause \
        calls only a function that does no more than allocate and trap";
    OpaqueUnshown { clause, need }
        "{need} needs `{clause}`, and nothing shows it holds here";
    OpaqueUnmet { clause, need, callee, at, ty, b }
        "{need} needs `{clause}`, and nothing shows it holds here: `{callee}` on \
        line {at} states its clause only where `{ty}: {b}`, and no impl gives \
        `{ty}` that";
    OpaqueBroken { write, clause, need, line }
        "this {write} drops `{clause}`, which {need} on line {line} needs";
    FactOrder { word, ty }
        "`{word}<{ty}>(value)` names `{ty}`, which is no order: write an `Asc`, a `Desc`, \
        a `Then`, or a type parameter bound by `Order`";
    FactSubject { word, ty, order, elem }
        "`{word}<{order}>(value)` states a fact of an `Array<{elem}>`, and `value` is of \
        type `{ty}`";
    FactMissing { callee, arg, word, order }
        "`{callee}` needs `{word}<{order}>` of {arg}, and nothing shows it holds";
    FactOtherOrder { callee, arg, word, order, held }
        "`{callee}` needs `{word}<{order}>` of {arg}, and it holds `{word}<{held}>`";
    FactBroken { callee, arg, word, order, write, at }
        "`{callee}` needs `{word}<{order}>` of {arg}, and the {write} on line {at} may \
        break it";
    ResultFactMissing { name, word, order }
        "the result of `{name}` holds `{word}<{order}>`, and nothing shows the value \
        returned here does";
    FrameUnkept { name, state }
        "the result clause of `{name}` keeps every key of `{state}`, and a write \
        of `{state}` before this return may add or drop one: only a write \
        whose callee keeps every key, or one at a key `{state}` holds, keeps them";
    CarryUnshown { name, says }
        "the result clause of `{name}` states `{says}` for every `j`, and this \
        return does not show it: a call whose clause states it, or a `for` over \
        every key that ends each turn with it, does";
    FactUnproved { why }
        "the logic kernel accepts no proof of a fact the judgment derives here: {why}";
    ResultFactBroken { name, word, order, write, at }
        "the result of `{name}` holds `{word}<{order}>`, and the {write} on line {at} \
        may break it";
    LetClauseForm { name }
        "the `where` clause of `{name}` may compare only `value`, its `.length`, \
        `.byteLength` or integer field, the `.length` of its field, and integer \
        literals, of one integer type, or sums and literal multiples of them over \
        `Int64`, and state facts of `value`, joined by `&&`";
    LetClauseName { binding, name }
        "the `where` clause of `{binding}` names `{name}`, which is no local name in scope: \
        a `let` clause states a rule of `value` and the names before it";
    PromiseMissing { name, word, order }
        "`{name}` promises `{word}<{order}>(value)`, and nothing shows the value it is \
        given here holds it";
    PromiseBroken { write, at, name, line, word, order, ty }
        "the {write} on line {at} may break the promise of `{name}` on line {line}, \
        `{word}<{order}>(value)`"
        fix "drop the promise first: `let mut ys: {ty} = {name}`";
    ClauseBroken { write, at, name, line, word, order }
        "the {write} on line {at} may break the clause of parameter `{name}` on line \
        {line}, `{word}<{order}>(value)`, which holds after every write of a `modify` \
        parameter";
    ResultClauseForm { name }
        "the `where` clause on the result of `{name}` may compare only `value`, a \
        `read` or `modify` parameter, the `.length`, `.byteLength` or integer field of \
        one, the `.length` of a field of one, `old(e)` of a parameter or a part of one, \
        and integer literals, of one integer type, or sums and literal multiples of them \
        over `Int64`, joined by `&&` and `||` and negated by `!`";
    OldOutside {}
        "`old(e)` is the value of `e` where a call starts, so only a result clause \
        names it, and a loop's rule where a call takes `old(xs)` of a `modify` parameter";
    MeasureForm { line }
        "the loop on line {line} counts down something other than a number: `decreases m` \
        takes an `Int64` sum of its names and integer literals";
    MeasureInside {}
        "`decreases(m)` inside a `where` is now a clause of its own, after the rules: \
        `while k > 0 where k >= 0 decreases k`";
    MeasureStart { line, m, why }
        "the measure of the loop on line {line}, `{m}`, may be negative where the loop \
        turns: {why}";
    MeasureFall { line, m, at, why }
        "the measure of the loop on line {line}, `{m}`, may not fall on a turn that ends \
        on line {at}: {why}";
    InvariantForm { line }
        "the invariant of the loop on line {line} may compare only names in scope, \
        their `.length`, `.byteLength` or integer field, the `.length` of a field of \
        one, and integer literals, of one integer type, or sums and literal multiples \
        of them over `Int64`, joined by `&&`";
    InvariantName { line, name }
        "the invariant of the loop on line {line} names `{name}`, which is no local \
        in scope";
    InvariantBinds { line, name }
        "the invariant of the loop on line {line} names `{name}`, which the loop binds";
    ValueWriteBreaks { write, binding, line, why }
        "`{write}` may break the promise of `{binding}` on line {line}, which is read \
        later; prove it or end `{binding}` first: {why}";
    InvariantEntry { line, inv, why }
        "the invariant of the loop on line {line}, `{inv}`, does not hold where the \
        loop starts: {why}";
    InvariantTurn { line, inv, at, why }
        "the invariant of the loop on line {line}, `{inv}`, may not hold after a turn \
        that ends on line {at}: {why}";
    ResultClauseName { name, param }
        "the `where` clause on the result of `{name}` names `{param}`, which is no \
        parameter of `{name}`";
    ResultClauseChanges { name, param, cap }
        "the `where` clause on the result of `{name}` reads `{param}`, a `{cap}` \
        parameter the body may change";
    AwaitMissing { callee }
        "`{callee}` waits, and its call has no `await` or `fork`"
        fix "write `await` to wait for it here, or `fork` to run it in a task of its own";
    ReleaseWaits { callee }
        "`{callee}` waits, and the end of the value calls it, where no `await` can stand"
        fix "do what waits in a function that takes the value with `consume`, `await` that \
        call where the value ends, and keep in `release` only what does not wait";
    CopyWaits { callee }
        "`{callee}` waits, and the copy of a value that holds one calls it, where no \
        `await` can stand"
        fix "write `await part.copy()` for that part and build the value from the copies";
    AwaitMissingValue { callee }
        "`{callee}` waits, and its call has no `await`"
        fix "write `await` before the call";
    AwaitNoWait { callee } "`await` marks a call that waits, and `{callee}` does not wait";
    ForkValue { name }
        "`fork` starts a call of a declared function or a method, and `{name}` is a \
        function value"
        fix "fork a function that calls `{name}`";
    ForkTakesValue { callee }
        "`fork` cannot start `{callee}` over a function value: the task may outlive what \
        the value captures"
        fix "fork a function that takes no function value, or `await` the call here";
    ForkInRegion {}
        "`fork` cannot start a task inside a `region`: the task may outlive the region's arena";
    RegionAllocator {}
        "`region in` takes a local variable declared with `let mut`, or a `modify` parameter"
        fix "store the allocator in a `let mut` before the region";
    RegionAllocatorScalar { name, ty }
        "`{name}` is the allocator of a `region`, and its type `{ty}` is no record or union"
        fix "keep the value in a field of a record that implements `Places`";
    RegionUsesAllocator { name }
        "`{name}` is the allocator of the enclosing `region`, so nothing in the region may \
        use it";
    AwaitInRegion {}
        "`await` may not stand inside a `region in`: another task would allocate from this \
        region's allocator"
        fix "wait before the region, or after it";
    ForkScopedResult { ty }
        "`fork` cannot start a call that answers `{ty}`, which holds a `Scoped` value"
        fix "discharge the scoped value inside the call, and return what it gave";
    ForkNoWait { callee } "`fork` starts a call that waits, and `{callee}` does not wait";
    ForkModify { arg, callee, place }
        "`fork` hands its task every argument, and argument {arg} of `{callee}` is \
        `modify`: the task may outlive `{place}`"
        fix "return the value from `{callee}` instead";
    AwaitInside { callee, param }
        "`{callee}` waits only because it calls `{param}` with no `await`"
        fix "pass a function that does not wait";
    EffectsBeyond { callee, param, most, over, why }
        "`{callee}` takes a `{param}` whose effects are at most {most}, and the function \
        given here also has {over}{why}"
        fix "do that work before or after the call, or give a parameter passed on here an \
        `effects` clause of its own";
    ClaimEffects { name, callee, most, over, why }
        "`{name}` breaks its `where` clause: `{callee}` takes a function whose effects are at \
        most {most}, and `{name}` also has {over}{why}"
        fix "move that work out of `{name}`, or remove that part of its clause";
    ClaimOfValue { name, value }
        "`{value}` stands in a part of the `where` clause of `{name}` that is about `{name}` \
        itself: the compiler settles that part, and no call gives it a value"
        fix "join the two parts with `&&`";
    ClaimGeneric { name }
        "`{name}` is generic, so its `where` clause cannot be about `{name}` itself: the compiler \
        settles such a part once, and each type of a call makes another function"
        fix "promise it of a function that calls `{name}` with its types";
    ClaimOutside { callee }
        "`{callee}` asks about a function while the program compiles, and only the `where` clause \
        of that function can ask"
        fix "write it after the result type of the function, as in `where {callee}(..)`";
    LaneApart { window, why }
        "two turns of this loop may meet at one element: a turn has {window} to itself, and \
        this index may be outside it: {why}"
        fix "index by the loop's variable, read from an array the loop does not write, or only \
        add to its elements";
    LaneStore { name }
        "a turn of this loop writes `{name}`, which every other turn shares: a turn may \
        write only its own elements of an array from outside the loop, or an integer that \
        the turns only add to, or only join by one of `&`, `|` and `^`, and do not read";
    LaneClaimed { name }
        "a turn of this loop replaces an element of `{name}` that owns memory, and another turn \
        may replace the same one"
        fix "store numbers or records of numbers, and make the rest from them after the loop";
    LaneWhole { name }
        "a turn of this loop reads `{name}` whole, and other turns write its elements"
        fix "read its elements by the loop's variable, or copy the array before the loop";
    LaneElement { name, array }
        "a turn of this loop reads `{name}`, a name from before the loop for `{array}` or a part of \
        it, and other turns write elements of `{array}`"
        fix "copy what the turns read before the loop, or read it in the turn by the loop's variable";
    LaneLeaves { what }
        "`{what}` may not leave a loop whose turns run at once: the other turns run to their end";
    LaneEffects { most, over, why }
        "the turns of this `parallel` loop run at once, so their effects are at most {most}, and a turn \
        also has {over}{why}"
        fix "do that work before or after the loop";
    LaneOutside { name, why }
        "{name} reads or writes what a device holds, and only a kernel may{why}"
        fix "do it in a function or loop the device runs, or read with a call that waits, such as \
        `await a.get(i)`";
    ElseLeaves { what }
        "`{what}` may not leave a region with an `else`: what the region changed is kept only where \
        it ends"
        fix "set a variable in the region, and leave after it";
    ElseChanges { name }
        "a region with an `else` may not change `{name}` in place, or read it after assigning it, \
        because the `else` finds it as it was before the region"
        fix "change a copy in the region, and assign it: `let mut changed = {name}.copy()`, and at \
        the end `{name} = changed`";
    ElseTakes { name }
        "a region with an `else` may not take `{name}` from outside it, because the `else` finds it \
        as it was before the region"
        fix "take `{name}.copy()`, or move `{name}` after the region";
    ElseEffects { over, why }
        "a `region` with an `else` may only do what the `else` can undo, and this one has {over}{why}"
        fix "do that work before or after the region";
    EffectsOverClause { name, most, over, why }
        "`{name}` states effects of at most {most}, and its body also has {over}{why}"
        fix "move that work out of `{name}`, or add the missing effects to its clause";
    EffectsOverMember { name, protocol, member, most, over, why }
        "`{protocol}.{member}` has effects of at most {most} in every impl, and `{name}` also has \
        {over}{why}"
        fix "move that work out of `{name}`";
    EffectsOfNoFn { name, param }
        "the `effects` clause of parameter `{param}` of `{name}` bounds a function, and \
        its type is no `fn` type";
    InitializerWaits { callee }
        "a module-state initializer cannot wait, and `{callee}` waits: state is set \
        before `main` runs";
    MemberGivesValue { member }
        "`{member}` gives a value, so a change of it would be lost: only a member with \
        `-> modify T` gives a place to change"
        fix "give `{member}` a result `-> modify T`, or change a copy and store it";
    MemberOfGivenPlace { member, first }
        "`{member}` may not change what `{first}` gives in the same statement: pass what \
        `{first}` gives to a function with a `modify` parameter, and call `{member}` there";
    GivenPlaceHolds { member, want, got }
        "the place that `{member}` gives holds {want}, and the value is {got}";
    GivenPlaceChanged { place }
        "`{place}` is changed here while this statement holds one of its entries, which may be \
        gone after the change"
        fix "compute the value in a `let` before this statement";
    ModifyNotMut { fname, arg, vn }
        "`{fname}` argument {arg} is `modify`, so `{vn}` must be \
        declared `mut`";
    ModifyTemporary { fname, arg }
        "`{fname}` argument {arg} is `modify`; pass a mutable \
        variable, not a temporary";
    ModifyEntry { root }
        "a call cannot change an entry of the map in `{root}` where it lies, because the \
        key may be missing"
        fix "change a copy of the value, and store it with `[key] = ..`";
    RefinedHandoff { fname, arg, aty, pty }
        "`{fname}` argument {arg} takes {pty} to write, and a write could break the rule of \
        `{aty}`"
        fix "state the rule of `{aty}` in the result clause of `{fname}`, or write into a copy \
        of type {pty}";
    ModifyExactType { fname, arg, pty, aty }
        "`{fname}` argument {arg} is `modify` and needs exactly \
        {pty}, found {aty} (width subtyping is read-only: a wider \
        record could lose fields on write-back)";
    ParamConflict { t, bound, aty } "type parameter `{t}` is both {bound} and {aty}";
    ExpectedOption { aty } "expected Option, found {aty}";
    ExpectedResult { aty } "expected Result, found {aty}";
    Expected { pty, aty } "expected {pty}, found {aty}";
    StateLiteralInline { name, found, want }
        "`{name}` is module state of type {found}, an array of fixed length, and this use needs {want}"
        fix "write its type: `let {name}: {want} = ..`";
    ArgExpected { pty, aty } "argument expects {pty}, found {aty}";
    ArrayOpReceiver { op } "`{op}` needs a plain array variable as its receiver";
    GenImpure { name, reason } "`gen fn {name}` is not comptime-pure: it {reason} ({HINT})";
    GenImpureVia { name, cur, chain, reason }
        "`gen fn {name}` is not comptime-pure: it reaches `{cur}` (via \
        {chain}), which {reason} ({HINT})";
    GlobalReadsItself { own_name }
        "module state `{own_name}` may not read itself in its \
        own initializer";
    GlobalReadsLater { own_name, name }
        "initializer of `{own_name}` reads `{name}`, a module-state \
        binding declared later: a global may only read earlier ones";
    GlobalCalls { own_name, name }
        "initializer of `{own_name}` may not call `{name}`: a \
        module-state initializer runs before `main`, so it may use only \
        literals, operators, built-ins, and functions imported from another \
        module (whose state initializes first)";
    ShowReturnsString { ret }
        "`Show`'s `toString` must hand back a String to render through, found {ret}";
    ExternConsume { func, param }
        "extern fn `{func}` parameter `{param}` may not be `consume`: the caller \
        across this boundary is JS, and it releases the String when the \
        call returns"
        fix "take `{param}: String` and store `{param}.copy()`";
    GoneModule { name, module }
        "`{name}` is `{module}`'s: add `import {{ {name} }} from \"{module}\"`";
    NeedsShow { shown, found } "`{shown}` needs a number, Bool, or String, found {found}";
    NeedsShowImpl { shown, found, key }
        "`{shown}` needs a number, Bool, or String, found {found}: say how it \
        renders with `impl Show for {key}`";
    NeedsShowHidden { shown, found, key }
        "`{shown}` needs a number, Bool, or String, found {found}: `{key}` has a private field, so \
        write an `impl Show for {key} {{}}` in its own module, or one with a `toString` here";
    LambdaAssignsCapture { name, line }
        "a lambda captures by read; it cannot assign to the captured \
        binding `{name}` (line {line})";
    LambdaMutatesCapture { name, line }
        "a lambda captures by read; it cannot mutate a field of the \
        captured binding `{name}` (line {line})";
    LambdaStoresIntoCapture { name, line }
        "a lambda captures by read; it cannot store into the captured \
        binding `{name}` (line {line})";
    LambdaDropsCapture { name, line }
        "a lambda cannot `drop` the captured binding `{name}` (line {line})";
    LambdaConsumesCapture { name, line }
        "a lambda cannot consume the captured binding `{name}` (line {line})";
    LambdaNestsLambda { line }
        "a lambda body may not contain another lambda literal in v1 (line {line})";
    ModifyAliased { path, fname, root }
        "`{path}` is passed to `{fname}` as `modify` and read again in the \
        same call: a `modify` borrow is exclusive"
        fix "`{root}.copy()` for the second argument"
        fix "or split the call so the two accesses do not overlap";
    StateLent { state, callee, user }
        "`{callee}` is given `{state}` as `modify`, and {user} uses `{state}` during the \
        call: a `modify` borrow is exclusive"
        fix "use the parameter of `{callee}` in place of `{state}`"
        fix "or take the parameter away and write `{state}` by its name";
    UnterminatedString {} "unterminated string literal";
    UnterminatedEscape {} "unterminated escape in string";
    UnterminatedInterpString {} "unterminated string in interpolation";
    UnterminatedInterpChar {} "unterminated character literal in interpolation";
    UnterminatedInterp {} "unterminated `\\{{` interpolation";
    EmptyInterp {} "empty `\\{{ }}` interpolation";
    UnknownEscape { other } "unknown escape `\\{other}`";
    IntOutOfRange { text } "integer literal out of range: {text}";
    NumberTail {}
        "a number is decimal digits with an optional fraction and exponent (`1.5e-9`), \
        `0x` and hex digits, or `0b` and binary digits, with a single `_` allowed between \
        two digits";
    UnexpectedChar { c } "unexpected character {c}";
    ExpectedIdent { found } "expected identifier, found {found}";
    TheoremUnproved { name, why } "theorem `{name}` is not proved: {why}";
    PropByRules { name, why } "`{name}` is no proposition by its rules: {why}";
    ProofUnproved { name, why } "the proof of `{name}` does not hold: {why}";
    ProofEmpty {}
        "this `proof` block holds no case, so it proves nothing: write \
        `case result => omega` for the result clause, or delete the block";
    ResultFalse { name, clause, call, value }
        "the result clause of `{name}`, `{clause}`, is false: `{call}` returns {value}";
    TacticExpected { found }
        "expected a tactic (`intro`, `exact`, `apply`, `rw`, `simp`, `ring`, `rfl`, `omega`, \
        `decide`, `induction` or `cases`), found {found}";
    TopLevelExpected { found }
        "expected `fn`, `type`, `protocol`, `contract`, `impl`, or `let` at top level, \
        found {found}";
    AssocTypeAfterMethods { aname, name }
        "`type {aname}` must be declared before the methods of `{name}`: an \
        associated type is resolved where it is named, so a signature above \
        it cannot see it";
    ProjectionReceiver { name, want }
        "`fn {name}` returns `{want} T`, so its receiver must be \
        `{want} self`: the result is a place inside the receiver, \
        and the two capabilities name one access";
    ContractMemberExpected { name, found }
        "expected `let` or `fn` in contract `{name}`, found {found} \
        (a contract member is `let name: Type [= default]`, \
        `fn name(..) -> T [= default]`, or the open rule `fn *(..) -> T`)";
    ContractOpenRuleTwice { name, line }
        "contract `{name}` already has an open rule (line {line}): \
        a contract has at most one";
    ContractMemberFormChange { name, member, line }
        "contract `{name}` declares `{member}` as both a value and a function \
        (line {line}): alternative signatures are alternatives, not a \
        change of member form";
    ContractMemberTwice { name, member, line }
        "contract `{name}` already declares `{member}` (line {line}): only \
        `fn` members may have alternative signatures";
    ContractMemberNeedsType { name }
        "contract member `{name}` needs a type: write `let {name}: Type` \
        (a contract states the shape of an export, so the type is never inferred)";
    ContractMemberParams { name }
        "contract member `{name}` cannot take `(..)`: only the open rule \
        `fn *(..)` may leave its parameters open, because a named member's \
        arity is part of what the name promises";
    ContractOpenRuleDefault {}
        "a contract's open rule cannot have a default: it describes the shape of \
        exports whose names the contract does not know, so there is no absent \
        member for a default to supply";
    ImplAssocTypeOrder { aname, protocol, ty }
        "`type {aname} = ..` must be declared before the methods of \
        `impl {protocol} for {ty}`: an associated type is resolved where it \
        is named, so a method above it cannot see it";
    ImplAssocTypeClash { aname }
        "`type {aname}` collides with the `{aname}` this impl's head binds: \
        an associated type and a type variable are different things and \
        cannot share a name";
    ConsumeResult {}
        "a result is owned by its caller already: `-> consume T` is spelled `-> T`";
    ImportStarAs { found } "expected `as` after `import *`, found {found}";
    ImportStarFrom { ns, found } "expected `from` after `import * as {ns}`, found {found}";
    ImportEmpty {} "an import must name at least one binding: `import {{ name }} from \"..\"`";
    ImportFrom { found } "expected `from` after the import list, found {found}";
    ImportPathExpected { found }
        "expected a module path string or a generator call after `from`, \
        found {found}";
    InlineWhereBase { name }
        "an inline field `where` refines one record's fields, so the base of \
        `type {name}` must be exactly `{{ .. }}`: a merge (`&`) \
        cannot carry refinements";
    LazyAnonymous {}
        "a `lazy` field needs a named record type \
        (`type T = {{ field: lazy U }}`); an anonymous record \
        has no declaration to defer against";
    WhereAnonymous {}
        "an inline field `where` needs a named record type \
        (`type T = {{ field: .. where .. }}`); an anonymous record \
        has no name to attach the refinement to";
    ForallForm {}
        "a `forall` stands only as a frame conjunct of a result clause: \
        `forall j: K, j != k ==> f(s, j) == f(old(s), j)`, or \
        `forall j: K, f(s, j) == f(old(s), j)` for every key, where `k` is a \
        parameter and `s` a `modify` parameter, or as what the result has at \
        each key of an argument, `forall j: K, f(s, j) ==> g(value, j)`";
    BoundedForm {}
        "a quantifier `all(k in a..b, P)` or `any(k in a..b, P)` stands only as a \
        conjunct of a loop invariant or a result clause, guarded by `value ==>` or \
        `!value ==>` where the result is a `Bool`, or by `value == N ==>` where \
        `N` is a variant of it, as `None` is of an `Option`, and `P` is a conjunction of \
        comparisons of `Int64` sums and of calls that answer `Bool`, negated or not, \
        whose arguments are names and elements `xs[k]`, `xs[k + 1]` or `xs[k - 1]`";
    FrameOfBody { name }
        "the `forall` frame of `{name}` needs an `intrinsic` declaration: \
        the prover cannot show a body keeps it, and it is no run-time check";
    LazyWhere {}
        "a `lazy` field may not carry an inline `where`: name the \
        refinement type and defer that (`field: lazy Body`)";
    PartShape { name }
        "`{name}` is a named part, read as `v.{name}`: write it `fn {name}(modify self) -> modify T`, \
        with a body of one `return` of a field or an element of `self`, which it names once";
    PartOfItself { name } "the named part `{name}` is a place inside itself";
    PartOutside { name, ty, len }
        "`{ty}` has no `{name}`: it is an element past the end of an array of {len}";
    FreeFnCapability { name }
        "`fn {name}` cannot return a capability: a projection's result \
        is a place inside its receiver, and a free function has none. \
        Declare it on an `impl`.";
    ExportedExternBody {}
        "an exported extern needs a body: a body-less `extern fn` is an import";
    ExternBody {} "an `extern fn` has no body";
    IntrinsicOutsideStd { name }
        "`intrinsic fn {name}` is declared outside std: only a std module may \
        declare a function the machine supplies"
        fix "declare `{name}` with a body";
    IntrinsicTypeOutsideStd { name }
        "`intrinsic type {name}` is declared outside std: only a std module may \
        declare a type the compiler supplies";
    IntrinsicTheoremOutsideStd { name }
        "`intrinsic theorem {name}` is declared outside std: only a std module \
        may state a theorem the logic takes with no proof"
        fix "prove `{name}`: `theorem {name}(..) where .. {{ tactics }}`";
    UnknownEffect { name, word } "`{word}` in the `effects` of `{name}` names no effect";
    NestingTooDeep { max } "nesting exceeds {max} levels";
    AwaitNotCall {} "`await` marks a call: write `await f(..)`";
    ForkNotCall { operand }
        "`fork` starts a call in a task of its own, and `{operand}` is no call";
    GlobalNeedsInit { name }
        "module state `{name}` needs an initializer: write `let {name} = <value>` \
        (top-level `let` has no default value)";
    LetMutPattern { variant }
        "`let mut {variant}(..)`: a pattern binder is a borrow of the \
        scrutinee's payload; bind it, then `copy()` what you mutate";
    LetMutTuple {}
        "a pattern binds names that do not change: write `let (a, b) = ..`, then \
        `let mut` for the one you change";
    LetAlternatives {}
        "a `let` pattern takes no `|`: the rest of the block is its one body, so ask with \
        `if let` or `match`";
    LetElseFalls {}
        "the `else` of a `let` must leave the block: end it with `return`, `break`, \
        `continue` or a call that never returns";
    LetEmptyVariant { variant }
        "`let {variant}()` binds nothing: a payload-free variant is a \
        question, and `if let`/`match` are how it is asked";
    IndexAssignTarget {}
        "the left side of an index assignment `[i] = ..` must be \
        an array variable, a record field, or an array element";
    FieldAssignTarget {}
        "the left side of `[i].field = ..` must be an array \
        variable, a record field, or an array element";
    PushNoPlace {}
        "this `push` has no place to write back to, so it \
        would silently do nothing. Its receiver must be an \
        assignable place: a variable (`xs.push(v)`), or a \
        record field or an array element of one (`r.xs.push(v)`, \
        `a[i].xs.push(v)`), not a temporary. \
        `m.getOrInsert(k, []).push(v)` changes an entry of a map.";
    DefaultNoPlace {}
        "`a ?? b` is a value, so a change of it would be lost"
        fix "`m.getOrInsert(k, b)` gives the entry of a map to change, and adds `b` if the key is missing";
    PatRangeEnd { found }
        "a range in a pattern ends at an integer or a byte literal, found {found}";
    UnexpectedToken { found } "unexpected token in expression: {found}";
    InInterpolation { detail } "in interpolation: {detail}";
    InterpolationTrailing { src } "unexpected tokens after interpolation expression `{src}`";
    ProtocolCallNoValue { receiver, protocol }
        "`{receiver}::{protocol}` names the protocol of a method call and is not a value; \
        write `{receiver}::{protocol}.method(..)`";
    IfLetExpr {}
        "`if let` is a statement, not an expression: use `match` to bind \
        a pattern in an expression position";
    IfExprStatements {}
        "an `if` used as an expression takes a single expression in each \
        branch, not statements: use the statement form or a function for \
        multi-statement branches";
    FloorCannotInclude { artifact, target, module, what }
        "artifact `{artifact}` ({target}) cannot include `{module}`: {what}";
    FormatterInvariant {}
        "internal formatter error: output would change the parse (source left unchanged)";
    DeriveWroteDerive {} "a `toJson` or `fromJson` generator wrote a `toJson` or `fromJson` call";
    AudienceCannotImport { importer, from, imported, to }
        "`{importer}` is {from} and cannot import `{imported}`, which is {to}";
    ImplAwayFromType { protocol, ty, home, key }
        "`impl {protocol} for {ty}` must be declared in `{home}`, the module that declares `{key}`";
    ImplAwayFromPackages { protocol, ty }
        "`impl {protocol} for {ty}` is refused: an impl lives in the package that declares `{protocol}` or the one that declares `{ty}`; wrap `{ty}` in a record of this package";
    OperatorStated { protocol }
        "`{protocol}` cannot state an `operator`: the language's protocols state each of them, and a type implements theirs";
    LogicValue { ty }
        "a `{ty}` exists only in proofs, and a run-time body cannot hold one";
    ImplOfFromNat { ty }
        "`impl FromNat for {ty}` is refused: a literal builds a value through a natural number, which exists only in proofs until Vyrn has run-time big naturals, and a `{ty}` exists at run time";
    LengthFieldAndImpl { ty }
        "`impl Length for {ty}` is refused: `{ty}` has a field `length`, and `x.length` reads one or the other";
    GenImportsDeep { max }
        "generator imports nest more than {max} deep: a generator \
        likely imports itself with a growing argument";
    ImportCycle { cycle, key } "import cycle: {cycle} -> {key}";
    CannotLoad { key, why } "cannot load `{key}`: {why}";
    NoStdModule { module } "std has no module `{module}`";
    MovedStdModule { module, homes } "std has no module `{module}`: import {homes}";
    LawLost { name, clause, lock }
        "`{name}` no longer promises `{clause}`, which `{lock}` records and a caller \
        outside the build may rest on"
        fix "`vyrn laws accept` records the weaker law";
    LawRequired { name, param, clause, lock }
        "`{name}` requires `{clause}` of `{param}`, which `{lock}` does not record \
        and a caller outside the build may not prove"
        fix "`vyrn laws accept` records the stronger requirement";
    DeclaredByBoth { name, first, second }
        "`{name}` is declared by both `{first}` and `{second}`";
    DeclaredByBothLinked { name, first, second }
        "`{name}` is declared by both `{first}` and `{second}`, and the link renames \
        neither apart: a module sees both, or the name keeps its spelling, as an `extern` does";
    SourceTooLong { src_len } "src_len {src_len} exceeds the input buffer";
    NotUtf8 {} "the source is not valid UTF-8";
    UnicodeEscapeBrace {} "`\\u` must be followed by `{{HEX}}`";
    UnterminatedUnicodeEscape {} "unterminated `\\u{{` escape";
    UnicodeEscapeDigits {} "`\\u{{}}` needs hex digits";
    UnicodeEscapeScalar {} "invalid Unicode scalar in `\\u{{}}`";
    UnterminatedByte {} "unterminated byte literal";
    EmptyByte {}
        "empty byte literal; a byte literal holds exactly one byte, e.g. 'a' or '\\x0a'";
    UnterminatedByteEscape {} "unterminated byte escape";
    ByteHexDigits {} "`\\x` needs two hex digits";
    UnknownByteEscape { other } "unknown byte escape `\\{other}`";
    ByteNewline {} "raw newline in byte literal; write '\\n'";
    ByteNotAscii {}
        "byte literal must be a single ASCII byte; write the UTF-8 bytes explicitly";
    SingleQuotedString {}
        "single-quoted strings are not allowed: '..' is a single byte \
        (e.g. 'a', '\\n', '\\x41'); use \"..\" for text";
    SettingNotExported {}
        "a build sets a `setting` from outside its module, so it is exported: \
        `export setting name: Bool = false`";
    ModuleToFirst {}
        "`export module to` names who may import the file, so it stands once, before the first \
        declaration";
    ModuleStateExport {}
        "module state is not exportable: export accessor functions \
        (a top-level `let` is module-private in every module)";
    ExportNeedsDecl {}
        "`export` must be followed by `fn`, `type`, `protocol`, `contract`, \
        `setting`, `extern fn`, `gen fn`, `mut fn`, or `theorem`";
    ExportToExtern {}
        "an `extern fn` takes no `export to`: the JS host imports it, not a module";
    ForeignExport {}
        "a declaration of another language cannot be exported: the module that declares it holds what the \
        program trusts about the library. Export a function that calls it, or give a type an \
        `extern \"name\" impl`, which says that the library ends its values";
    ForeignImpl { of }
        "`extern impl` of `{of}`, which is no type of a library: declare `extern \"name\" type {of}` in \
        this module";
    ExportForm { func, ty }
        "`{func}` is exported from a library for another language, and {ty} has no form there \
        (allowed: integers, Float64, Float32, Bool, String, an Option of these, a record whose \
        fields are exported and hold numbers, Bools, fixed arrays of these or such records, an \
        Array of numbers or of such a record, and for a result also an Option or a Result of all \
        these)";
    ExportShape { func, what }
        "`{func}` is exported from a library for another language, and {what} has no form there: \
        leave out its `export`, or move it into another module";
    ForeignParamType { func, param, ty }
        "foreign function `{func}` parameter `{param}` has type {ty}, which has no form in \
        another language (allowed: integers, Float64, Float32, Bool, String, an Option of these, an \
        Array of integers or floats, a foreign type of this module, an Option of one, a foreign \
        record of this module, an Array of one, and a function that takes these, an Option \
        only of a foreign type, and returns a number, a Bool, a String or nothing)";
    ForeignFieldType { record, field, ty }
        "record `{record}` of another language has the field `{field}` of type {ty}, which has no \
        form there (allowed: integers, Float64, Float32, Bool, a fixed array of these such as \
        Array<Float32, 4>, and a record that is declared the same way above this one)";
    ForeignFieldRule { record, field }
        "the field `{field}` of `{record}` has a rule, and a record of another language can have \
        none: the library can write any value there. Check the value where the program uses it";
    ForeignReturnType { func, ty }
        "foreign function `{func}` returns {ty}, which has no form in another language (allowed: \
        integers, Float64, Float32, Bool, String, an Array of integers or floats, a foreign type of \
        this module, a foreign record of this module, an Array of one, an Option or a Result of \
        these, and nothing)";
    ForeignEffects { func }
        "foreign function `{func}` has an `effects` clause other than `effects waits`, which makes \
        the call on another thread: what else a library does, nothing can check";
    ForeignWaitsFunction { func, param }
        "foreign function `{func}` has `effects waits`, so another thread makes its call, and no \
        other thread may run the function that `{param}` lends. Leave out the clause, or the \
        parameter";
    ForeignModify { func, param, ty }
        "foreign function `{func}` parameter `{param}` may not be `modify` of {ty}: the \
        library has no way to replace a String. Take `modify Array<UInt8>`, a buffer it fills";
    ForeignConsume { func, param }
        "foreign function `{func}` parameter `{param}` may not be `consume`: the library \
        borrows the bytes for the call and does not free them";
    ForeignLibrary { library }
        "no library `{library}`: name it under `libraries` in vyrn.von, as a `CLibrary` of \
        std/foreign/c or a `RustLibrary` of std/foreign/rust";
    AnnotationTarget {}
        "an annotation sits on a `type` declaration, a field, a variant, a function, \
        a parameter of one or a `test`";
    ParamDefault {}
        "only a function with a body gives a parameter a default: an `extern fn`, an \
        `intrinsic fn`, a projection, a protocol's member and an impl of one take every argument";
    DefaultAnonymous {}
        "only a field of the outermost record of a `type` declaration has a default: \
        name this record type and give the default there";
    FieldDefaultType { field, ty, vty }
        "the default of `{field}` is {vty}, and the field is {ty}";
    FieldDefaultConstant { field }
        "the default of `{field}` is not a constant: write a literal, or an array, a map, a \
        record or a member of constants";
    FieldDefaultEndless { field, name }
        "the default of `{field}` holds a record `{name}` that takes the same default, so \
        it has no end: give `{field}` in that record";
    DocAnonymous {}
        "a `///` doc on a field needs the outermost record of a `type` declaration; \
        name this record type and document it there, or write `//`";
    AnnotationAnonymous {}
        "an annotation on a field needs the outermost record of a `type` declaration; \
        an anonymous record has no declaration to carry it";
    LambdaNotHere { form, fix }
        "`{form} ...` is not a lambda here; a lambda takes its parameters before an arrow"
        fix "{fix}";
    ArgNameHere {} "an argument has a name only in a call of a function"
        fix "leave the name out";
    ArgNamesNothing { name }
        "`{name}` is not a declared function, so its arguments have no names"
        fix "leave the names out";
    ArgNamesCase { name, fix } "`{name}(..)` takes its values without names" fix "{fix}";
    ArgNoParam { name, arg, has } "`{name}` has no parameter `{arg}`; it has {has}";
    ArgGivenTwice { name, arg } "the call gives `{arg}` of `{name}` twice";
    ArgBeforeNamed {} "an argument without a name comes before those with one";
    ArgLeftOut { name, arg } "the call of `{name}` gives no `{arg}`";
    ArgSkipsDefault { name, arg }
        "the call of `{name}` leaves out `{arg}`, whose default is no literal, and gives a later one"
        fix "give `{arg}` too";
    SkeletonDetail { detail } "`vyrn\"..\"` skeleton does not parse: {detail}";
    SkeletonUnparsable {} "`vyrn\"..\"` skeleton does not parse as Vyrn code";
    ImportNamespaceBuiltin { spec }
        "`{spec}` cannot be imported as a namespace (`import * as`): its names \
        are builtins; import them by name or use them directly";
    GenImportConstArgs { name }
        "generator import `{name}(..)` needs compile-time-constant arguments (v1: \
        string / integer / boolean literals)";
    GenImportNotGen { name }
        "`{name}` is not an imported `gen fn`: a generator import target must be an \
        exported `gen fn` in a module this file imports";
    GenImportArity { name, want, got } "generator `{name}` takes {want} argument(s), got {got}";
    GenImportNotCode { name, ret } "generator `{name}` returns `{ret}`; an imported generator returns `Code`";
    GenModuleReread { module, why } "cannot re-read generator module `{module}`: {why}";
    IslandRow { sentence } "{sentence}";
    GenFailed { name, args, trap } "generator `{name}({args})` failed: {trap}";
    NamespaceBoundTwice { ns } "namespace `{ns}` is bound twice in this module";
    NamespaceCollides { ns }
        "namespace `{ns}` collides with a top-level declaration or import \
        of the same name in this module";
    ImportedTwice { local } "`{local}` is imported twice into this module";
    AliasClashes { local }
        "import alias `{local}` clashes with a top-level declaration of \
        the same name in this module";
    ImportedUnderAlias { orig, local }
        "`{orig}` is not in scope: it was imported as `{local}`; use \
        that name (or import `{orig}` too)";
    NamespaceNoMember { ns, target, member }
        "namespace `{ns}` (module `{target}`) has no exported member `{member}`: \
        namespaces reach exported declarations only, one level deep";
    NotNamespace { ns } "`{ns}` is not an in-scope namespace";
    DotCallsFunction { recv, name }
        "`{recv}.{name}(..)` is refused: `{name}` is a plain function, and a dot call reaches only its receiver type's own functions and protocol members; call `{name}({recv}, ..)`";
    StaticByDot { ty, name }
        "`{ty}.{name}` takes no `self`, so a dot call cannot call it; write `{ty}.{name}(..)`";
    AmbiguousOwned { recv, name, ty, protocol }
        "`{recv}.{name}(..)` is ambiguous: `{ty}` has its own `{name}`, and protocol `{protocol}` declares one; write `{recv}::{ty}.{name}(..)` or `{recv}::{protocol}.{name}(..)`";
    OwnedAwayFromType { ty, module }
        "`impl {ty} {{ .. }}` is refused here: a type's own functions live in the module that declares it, `{module}`";
    OwnedNamesField { ty, name }
        "`{ty}.{name}` is refused: `{ty}` has a field `{name}`, and `.{name}` on a `{ty}` names one or the other";
    StaticUnbound { tp, name }
        "`{tp}.{name}(..)` calls a static member of `{tp}`'s bound, and `{tp}` has no bound: \
        bound it by a protocol that declares `{name}`";
    TypeLacksFunction { ty, name, module }
        "`{ty}` has no function `{name}`: no `impl {ty}` in `{module}` declares one";
    NamespaceDepth { path }
        "`{path}` goes two levels into a namespace, which is one level deep";
    NamespaceNotValue { name } "namespace `{name}` is not a value";
    NotExported { name, target }
        "`{name}` exists in `{target}` but is not exported: \
        add `export` to its declaration";
    SettingImported { name, target }
        "`{name}` of `{target}` is a setting, which only its own module reads: export a \
        function that returns it";
    ModuleOnlyTo { target, importers }
        "`{target}` may be imported only by {importers}";
    ExportedOnlyTo { name, target, importers }
        "`{name}` is exported from `{target}` only to {importers}";
    NotDefinedIn { name, target, def_module }
        "`{name}` is not defined in `{target}` (it lives in \
        `{def_module}`)";
    TargetLacks { target, name } "`{target}` does not define `{name}`";
    NotImported { what, name, def_module }
        "{what} `{name}` is defined in `{def_module}` but not \
        imported here: add it to an `import {{ .. }} from` list";
    MemberNotImported { name, protocol, module, others }
        "`{name}` is a member of the protocol `{protocol}`, which is not imported here: add \
        `import {{ {protocol} }} from \"{module}\"`{others}";
    MockOutsideTest { verb, name }
        "`{verb}` is only available inside a `test` block, and `{name}` calls it";
    MockNoFunction { verb }
        "`{verb}` takes the name of a declared function first";
    MockGen { verb, name }
        "`{verb}` cannot stand for `{name}`, a `gen fn`: it runs in the compiler, before \
        any test";
    MockManyBodies { verb, name }
        "`{verb}` cannot stand for `{name}`: it is generic or takes a function, so the \
        program holds a body of it for each use"
        fix "`{verb}` a function that calls `{name}`";
    MockTakesFn { verb, name, param }
        "`{verb}` cannot stand for `{name}`: its `{param}` holds a function, and a \
        function type may not take one"
        fix "`{verb}` a function that calls `{name}`";

    // The ownership and typed judgments' rules, which `vyrn-lower` states.
    // A hole there is text the site renders: a type as its body speaks it,
    // or a clause such as a taker or a borrow's kind. A row named for a way
    // out (`CopyForJs`, `SwapRemove`) renders one fix line, which a site
    // adds under another row when its own state picks it.
    //
    // Shapes A to D: the kernel's flow rules, at a use (A), where a scope
    // ends (B), where edges join (C) and at a loop's back edge (D).

    // A use after a declared `consume`, a `drop`, or a linear value's take.
    Consumed { read, what, by, l }
        "`{read}` is {what} here but was already consumed by {by} on line {l}\n  (a \
        `consume` parameter takes ownership; the value can't be used afterward)";
    DroppedAfterConsume { read, by, l }
        "`{read}` is dropped here but was already consumed by {by} on line {l}";
    // A use after any other take, at the take.
    Moved { s, by, here, what }
        "`{s}` was moved here into {by}\nline {here}: ... and `{s}` is {what} again here"
        fix "`{s}.copy()` if both sides need a value";
    // A use after a placed release.
    Released { s, what } "`{s}` is {what} here after it was released";
    // A read of an alias whose place was written, at the write. `written` says who
    // writes: this line, or another task during its `await`.
    AliasRead { place, written, s, here, what, src, at }
        "`{place}` {written} while `{s}` still reads out of it\nline {here}: ... and \
        `{s}` is {what} again here"
        fix "`{src}.copy()` on line {at}, so `{s}` is a value of its own";
    // Module state that a lambda reads, captured at the call that takes the lambda.
    StateCaptured { place, written, here, by }
        "`{place}` {written} while the function given to {by} still reads it at line {here}"
        fix "copy it to a name of its own before this line, `let own = {place}.copy()`, and read \
        `own` in the function";
    // An operand that a later operand of its expression writes, at the operand.
    OperandChanged { s, what }
        "`{s}` is {what} here, but a later part of the same expression changes it first"
        fix "`{s}.copy()`, so the value from before the change is used"
        fix "a `let` before this line for the part that changes `{s}`, so the changed value is used";
    // A `consume` argument and a place overlapping it, handed to one call.
    ConsumedAndPassed { s, by, o }
        "`{s}` is consumed by {by}, and `{o}` is passed to the same call, so the callee could \
        read what it frees"
        fix "`{s}.copy()` for the `consume` parameter";
    // An argument that reads a global the callee stores into.
    StateRead { place, written, s, here, what }
        "`{place}` {written} while `{s}` still reads out of it\nline {here}: ... and \
        `{s}` is {what} again here";
    WholeWithHole { s, path, here, l }
        "`{s}{path}` was taken out of `{s}` here\nline {here}: ... and `{s}` is used as a \
        whole here, with the hole still in it"
        fix "`{s}{path}.copy()` on line {l} if `{s}` is still needed whole"
        fix "write `{s}{path}` back before this line";
    ReadInHole { s, h, here }
        "`{s}{h}` was moved here into `consume`\nline {here}: ... and `{s}{h}` is used again \
        here"
        fix "`{s}{h}.copy()` if both sides need a value";
    StoreUnderHole { s, h, here, path }
        "`{s}{h}` was moved here into `consume`\nline {here}: ... and `{s}{path}` is written \
        here, under the hole";
    // A written `drop` of a name with a hole.
    DropWithHole { s, h, l }
        "`{s}` may not be dropped: `{s}{h}` was taken out of it on line {l}, and `drop` \
        releases the whole binding"
        fix "write `{s}{h}` back before the `drop`, so the binding is whole again"
        fix "delete the `drop`: the block's exit releases each part still here, and not the whole";
    ReleasedWithHole { info, h }
        "{info} is released whole although a `consume` took `{h}` out of it";
    // A store releases what it displaces, and a release is no disposal of a
    // must-use value.
    StoreOverMustUse { s }
        "`{s}` holds a must-use value, and a store over it would release it undisposed"
        fix "dispose of the old value first: `drop` it, `close` it, or hand it to a `consume` \
            parameter";
    HeldAtExit { info, exit } "{info} is still held at {exit}: no release is placed for it";
    HeldAtArmEnd { info }
        "{info} is still held where its arm ends: no release is placed for it";
    JoinHole { info } "{info} has a `consume` hole on one edge of a join and not on another";
    LoopMoved { s, by }
        "`{s}` is consumed by {by} inside a loop, so it would be used again on the next \
        iteration";
    LoopBound { info } "{info} is bound inside a loop that would use it again on the next turn";
    LoopHole { s, h }
        "`{s}{h}` is consumed by `consume` inside a loop, so it would be used again on the \
        next iteration"
        fix "`{s}{h}.copy()` if both sides need a value";
    LoopHoleAt { info }
        "{info} has a `consume` hole at a loop's back edge it did not have at entry";

    // A linear binding a path leaves held, or disposes of inside a loop or on
    // one branch only, said once at the binding. `owed` in `vyrn-lower`
    // recognizes these two rows.
    NeverDisposed { s, a, ty } "`{s}` is {a} `{ty}` and is never disposed";
    // A linear binding used after its disposal, at the binding.
    DisposedTwice { s, a, ty } "`{s}` is {a} `{ty}` and is disposed more than once";
    // The note under either must-use row, by the row that obliges the type.
    OwedDeclared { ty, s }
        "`{ty}` declares `impl MustUse`, so a value of it must be handed on by name on every \
        path: passed to a `consume` parameter, forwarded by returning it, or released with \
        `drop {s}`";
    // A `_` binder owns the value and names nothing to dispose of it by.
    OwedUnnamed { ty, release }
        "a `_` binder gives the `{ty}` no name to hand on: bind a name, such as `t`, and pass \
        `t` to a `consume` parameter, return it, or release it with `{release}`";
    // A holder: the reader wrote `Array<Txn>` or a record with a `Txn` field,
    // and the row is `Txn`'s.
    OwedHeld { by, ty, s }
        "`{by}` declares `impl MustUse` and a `{ty}` holds one, so the `{ty}` must be \
        handed on by name on every path: passed to a `consume` parameter, forwarded by \
        returning it, or released with `drop {s}`, which releases what it holds";
    // A loop that owns its must-use elements, left before every turn ran.
    LeftUnreached { s, of }
        "`{s}` does not reach every element of `{of}`: a `break` or a `return` leaves the rest \
        undisposed"
        fix "let the loop run to its end, or take the elements one at a time with `pop` in a \
            `while` loop";
    // A temporary has no name to dispose of, so only a taking position
    // discharges it.
    OwedTemporary { ty }
        "a `{ty}` a call returns must fill a position that takes it: a `let`, a `consume` \
        parameter or a `return`";

    // Shape E, the flow-free rules: the kernel's at its use sites.

    // A `return` of a closure's captured binding.
    ReturnedCapture { s }
        "`{s}` may not be returned from a closure: it is a captured binding, and the \
        closure's result is its caller's";
    // A `return` of a borrow from an `export extern fn`: the JS caller releases
    // what it is handed.
    ReturnedToJs { s, what }
        "`{s}` may not be returned from an exported function: it is {what}, and the JS \
        caller releases what it is handed";
    ReturnedBorrow { s, what } "`{s}` may not be returned: it is {what}, and a return is owned";
    // A take of a borrow; `may_not` names the taker.
    TakenBorrow { may_not, what } "{may_not}: it is {what}";
    // A whole take of a declared release's receiver.
    TakenReceiver { s }
        "`{s}` may not be moved out of its `release`: a new owner would release it again"
        fix "`match consume {s}` or `consume {s}.field` takes it apart";
    CopyToOwn { s } "`{s}.copy()` if the value should own it";
    CopyToChange { src, s } "`{src}.copy()` if the change is for `{s}` alone";
    ChangePlace { src } "change `{src}` itself if the change is meant for it";
    CopyForCaller { s } "`{s}.copy()` if the caller needs its own value";
    CopyForJs { s } "`{s}.copy()`: an `export extern fn` owns its result";
    CopyFromJs { s }
        "`{s}.copy()`: an `export extern fn` may not take ownership of a String its JS \
        caller releases";
    CopyForCallee { path } "`{path}.copy()`: the callee owns its copy";
    CopyBoth { path } "`{path}.copy()` if both sides need a value";
    ConsumeParam { of } "declare the parameter `{of}: consume ..` if this function should own it";
    ConsumeNamedFn { of }
        "a named function with `{of}: consume ..`, called directly, if it should own it";
    ForInConsume { path, of } "`for {path} in consume {of}` if the loop should take the elements";
    ConsumePrefix { path, root }
        "`consume {path}` if `{root}` should give it up: the field is dead afterwards";
    // Module state read whole, handed to a `consume` parameter.
    ModuleStatePassed { g, by }
        "module state `{g}` may not be passed to a `consume` parameter via {by}: nothing may \
        take ownership of module state (it lives for the whole module and is never dropped)";
    ModuleStateConsumed { g, by }
        "module state `{g}` may not be consumed by {by}: nothing may take ownership of \
        module state (it lives for the whole module and is never dropped)";
    // Module state, or a projection of it, returned.
    ReturnedModuleState { s }
        "`{s}` may not be returned: it is module state, which nothing may take, and a return \
        is owned"
        fix "`{s}.copy()`: the caller releases what it is handed";
    TakenModuleState { may_not, s } "{may_not}: it is module state, which nothing may take"
        fix "`{s}.copy()`: the callee releases what it is handed";
    // A named binding read out of a place, which a call rebuilds.
    RebuiltBorrow { s, src, here, by }
        "`{s}` is read out of `{src}` here: a place that owns it\nline {here}: ... and {by} \
        takes `{s}`, so `{s}` must be a value of its own"
        fix "`{src}.copy()` if `{s}` should own what {by} rebuilds";
    // A name read out of a place, which a store or a `modify` call changes.
    WrittenAlias { s, src, here, by }
        "`{s}` is read out of `{src}` here: a place that owns it\nline {here}: ... and {by} \
        changes `{s}`, so `{s}` must be a value of its own";
    DroppedBorrow { s, kind } "`{s}` may not be dropped: it is {kind}"
        fix "`consume` the place where `{s}` is bound, so `{s}` takes the value rather than \
            naming it"
        fix "delete the `drop`: the place that owns it releases it";
    EscapingCapture { s, what }
        "`{s}` may not be captured by a closure that outlives this call: it is {what}";
    ReleasedUnowned { info } "{info} is released although the body does not own it";

    // Shape E: the builder's, at the construct.

    ElementTaken { path } "`{path}` may not be taken: an element is not a place a take reaches";
    SwapRemove { container }
        "`{container}.swapRemove(..)` returns the element and leaves the container one shorter";
    LoopTakesNothing {}
        "`consume` here has nothing to take: the loop already owns a container that is not a \
        binding"
        fix "drop the `consume`: the elements are already owned";
    ConsumeTakesNothing {}
        "`consume` here has nothing to take: the value is already owned, so there is no \
        place to leave a hole in"
        fix "drop the `consume`: the value is already owned";
    ConsumedBorrow { root, what } "`{root}` may not be consumed: it is {what}";
    ModifyLeftEmpty { s, at }
        "`{s}` holds no value where {at}: `consume` took it, and the caller reads the place \
        of a `modify` parameter after the call"
        fix "store a value into `{s}` first";
    // A declared release takes its value whole, so only the module that
    // declares the type takes one apart.
    TakenApart { what, t }
        "{what} takes apart a `{t}`, and another module declares the release of `{t}`"
        fix "take the part out through a function of the module that declares `{t}`"
        fix "move the release onto the part, so `{t}` declares none";
    HandedOutOfLoopArm { a }
        "`{a}` may not be handed out of an arm inside a loop: the result is released on \
        every turn, and `{a}` is bound outside the loop"
        fix "`{a}.copy()` if the arm should hand out a value of its own";

    // Shape E: `typed`'s, over every row.

    StoreRuled { n, name }
        "cannot mutate a field of `{n}` in place (its `where` invariant could be broken \
        mid-update); rebuild it: `{name} = {n} {{ .. }}`";
    StoreRefined { n, name }
        "cannot write into `{name}` in place: a write could break the rule of `{n}`"
        fix "assign `{name}` a whole new value, which proves the rule";
    GroupRead { name }
        "`{name}` is read whole while a store into its field leaves its `where` rule \
        unchecked"
        fix "read `{name}` before the first store into its fields, or after the last";
    GroupCall { f, name }
        "`{f}` may read the caller's `{name}` while a store into its field leaves its `where` \
        rule unchecked"
        fix "call `{f}` before the first store into the fields of `{name}`, or after the last";
    GroupExit { what, name } "`{what}` leaves `{name}` with its `where` rule unchecked"
        fix "finish the stores into the fields of `{name}` before the `{what}`";
    GroupExitWhile { name }
        "the `while` condition leaves `{name}` with its `where` rule unchecked"
        fix "store into the fields of `{name}` in the loop body, not in its condition";
    GroupFalse { name, k, long, short, n }
        "this group of stores into `{name}` ends after line {k} with `{name}.{long}` longer \
        than `{name}.{short}`, which breaks the `where` rule of `{n}`"
        fix "store into `{name}.{short}` before any statement after line {k} that does not \
            store into `{name}`";
    PayloadUnshown { name, clause, why }
        "the result clause of `{name}`, `{clause}`, states a value a variant of the result holds, \
        which no build checks, and this `return` may break it: {why}";
    ProvedKept { what, why }
        "the {what} check stays at run time, and this module is in `proved` (vyrn.von): {why}";
    RemoveNotMut { op, name } "cannot `{op}` from `{name}` (declared without `mut`)";
    AssignNotMut { name } "cannot assign to `{name}` (declared without `mut`)";
    FieldNotMut { name } "cannot mutate a field of `{name}` (declared without `mut`)";
    StoreNotMut { name } "cannot store into `{name}` (declared without `mut`)";
    OutsideLoop { what } "`{what}` outside a loop";
    DropModuleState { name }
        "cannot `drop` module state `{name}`: it lives for the whole module and is reclaimed \
        at process exit";
    DropUnbound { name } "`drop` of unbound variable `{name}`";
    DropTypeParam { name, t }
        "cannot `drop` `{name}`: its type `{t}` is a type parameter, so this body cannot know \
        whether the instance owns heap. Release the value where its concrete type is known";
    DropNotHeap { name, t }
        "`drop` needs a value that owns heap (a String, an Array, a Map, or a record or union \
        holding one) or a type declaring `impl MustUse`, but `{name}` is {t}";

    // A state the builder and the placer rule out, met by the kernel.
    KernelDefect { what } "internal error: the kernel reached {what}; please report it";
    // A body the core builder did not build: a defect in the builder, since
    // the checker typed the body.
    CoreGap { what, body } "internal error: the core cannot state {what}, so `{body}` is not judged";
    CoreGapAt { what, detail, body }
        "internal error: the core cannot state {what} `{detail}`, so `{body}` is not judged";

    // The checker's sentences for what it types `Err`, which the builder
    // states from the facts.

    FunctionFallsThrough { name, owes } "function `{name}` must return {owes} on all paths";
    LambdaFallsThrough { owes } "this lambda must return {owes} on all paths";
    LiteralMisfit { kind, v, ty, range }
        "{kind} literal {v} does not fit {ty} (its range is {range})";
    LiteralOpenMisfit { kind, v, ty }
        "{kind} literal {v} does not fit {ty} at every size: it must fit 8 bits, the smallest"
        fix "write `{ty}({v})`, which keeps the low bits";
    ShiftOutOfRange { amt, bits }
        "shift amount {amt} is out of range for a {bits}-bit value (valid range is 0..{bits})";
    InvalidRegex { pat, err } "invalid regex `{pat}`: {err}";
    MatchNeedsPattern {} "the right side of `=~` must be a string-literal pattern";
    ArrayLiteralTooLong { len, limit }
        "this array literal has {len} elements, past the limit of {limit}\n  note: a literal \
        is lowered element by element into one call frame, so its length is a compile-time \
        cost on both backends\n  note: a table this long belongs in a file the program \
        reads, not in the program";
    AtInstance { call, name } "`{call}` makes this type: give `{name}` another argument";
    InlineTooLarge { name, bytes, ty, max }
        "`{name}` needs {bytes} bytes of stack for one `{ty}`, past the frame limit of {max}\n  \
        note: a value this big belongs on the heap, as an `Array<T>`";
    BoundedArrayOverflow { len, n } "this literal has {len} elements but the slot is BoundedArray<_, {n}>";
    NegNeedsNumber { t } "unary `-` needs a numeric type, found {t}";
    NotNeedsBool { t } "unary `!` needs Bool, found {t}";
    BitNotNeedsInteger { t } "unary `~` needs an integer type, found {t}";
    NoField { ty, field } "type {ty} has no field `{field}`";
    StringLength {}
        "String has no `length`: use `byteLength` for bytes or `charCount()` for Unicode \
        scalars";
    FieldOnNonRecord { field, other } "cannot access field `{field}` on non-record type {other}";
    FieldOnSum { field, ty }
        "cannot access field `{field}` on `{ty}`, whose value is one of its cases: `match` it, and read `{field}` in the arm of the case that holds it";
    TryConstructNotScalar { name } "`{name}?(..)` is only for scalar refinement types and nominal scalar types";
    UnionConstruct { name } "`{name}` is a union, which has no constructor: construct one of its members";
    TryConstructArity { name, got } "`{name}?` takes 1 argument, got {got}";
    ConstructArity { name, got } "`{name}` construction takes 1 argument, got {got}";
    ConstructFrom { name, base, aty } "`{name}` is built from {base}, but the argument is {aty}";
    NotRecordType { name } "`{name}` is not a record type";
    RecordNoField { name, field } "record `{name}` has no field `{field}`";
    FieldSetTwice { field } "field `{field}` set twice";
    KeySetTwice { key } "the key `{key}` stands twice in this map, and a map holds one value for it";
    MissingField { field, name } "missing field `{field}` for `{name}`";
    CallArity { shown, want, got } "`{shown}` expects {want} argument(s), got {got}";
    RecordTypeArgs { name }
        "a record built from its values takes no type arguments, and `{name}` has some"
        fix "write the type where the value goes: `let x: {name}<..> = {name}(..)`";
    DefaultBeforeRequired { name, later }
        "`{name}` has a default and `{later}` after it has none: a call leaves out its last \
        arguments, so a parameter after one with a default has a default too";
    DefaultModify { name }
        "`{name}` is a `modify` parameter, so it takes no default: the function writes \
        through it to a place the caller names";
    NoTypeParams { shown }
        "`{shown}` declares no type parameters, so it takes no type arguments";
    ReceiverType { shown, pty, aty } "the receiver of `{shown}` expects {pty}, found {aty}";
    SchemaOfParam { name, t }
        "`{name}` reads the declaration of its type, and `{t}` is a type parameter; write the type \
        itself";
    AnyUncoded { shown, p, ty }
        "`{shown}` has no JSON for {ty}: an `any {p}` may hold a value of any type with an `impl \
        {p}`, and JSON cannot say which"
        fix "write a record of what `{p}` answers"
        fix "declare a union of the types, `type U = A | B`, whose JSON names each";
    NotCodable { shown, off } "`{shown}` cannot decode into `{off}` (not a codable type)";
    NotMakeable { name, off }
        "`{name}` cannot make a value of `{off}`: it makes numbers, `Bool`, `String`, and \
        records, tuples, unions, `Option`, `Result`, arrays and maps of them"
        fix "write a function that calls `{name}` for each part and builds the value";
    LambdaArgArity { got, callee, n, want }
        "this lambda takes {got} parameter(s), but `{callee}` argument {n} expects {want}";
    LambdaReturns { t, callee, r }
        "this lambda returns {t}, but `{callee}` expects it to return {r}";
    // `subject` and `owner` name the value: its binding, or "this".
    ValueArity { subject, got, callee, n, want }
        "{subject} is a {got}-argument function value, but `{callee}` argument {n} expects \
        {want}";
    ValueParam { owner, a, callee, b }
        "{owner} expects a {a} argument, but `{callee}` will pass it {b}";
    GenericFnArg { vn }
        "`{vn}` is generic and has a parameter that is a function, is not `read` or has a \
        `where` clause, so it cannot be passed as a function value";
    FnArity { vn, got, callee, n, want }
        "`{vn}` takes {got} argument(s), but `{callee}` argument {n} expects a {want}-argument \
        function";
    NotFnArg { callee, n, aty }
        "`{callee}` argument {n} must be a lambda `x -> ..`, a function name, or an expression \
        of `fn` type; found {aty}";
    LambdaReturnsSlot { t, exp, r }
        "this lambda returns {t}, but the expected function type `{exp}` returns {r}";
    FnAritySlot { name, got, exp, want }
        "`{name}` takes {got} argument(s), but the expected function type `{exp}` takes {want}";
    FnReturnsSlot { name, t, exp, r }
        "`{name}` returns {t}, but the expected function type `{exp}` returns {r}";
    BindUnit { name } "cannot bind `{name}` to a Unit value";
    AssignMismatch { name, to, vty } "`{name}` is {to} but assigned {vty}";
    ReturnMismatch { ret, vty } "return type mismatch: expected {ret}, found {vty}";
    ForOverLanes { t }
        "`for` runs its turns one after another, and {t} gives turns that may run at once"
        fix "write `parallel i in ..`";
    ParallelNeedsLanes { t }
        "`parallel` needs a type that implements `Lanes`, such as what `lanes(n)` of a device \
        gives, found {t}"
        fix "write `for` if the turns run one after another";
    ForNeedsIterable { t }
        "`for` needs an Array, a String, a Map, or a type that declares `impl Iterate` (a `size` \
        method and an `nth` projection, `fn nth(read self, ..) -> read T`), found {t}";
    NotRecordNoField { name, field } "`{name}` is not a record, so it has no field `{field}`";
    FieldValidated { field, fty }
        "field `{field}` is {fty} (a refinement type); assign an already-constructed `{fty}` value, \
        e.g. `{fty}(..)`";
    FieldMismatch { field, fty, vty } "field `{field}` is {fty} but assigned {vty}";
    MapStoreKey { name, key, k } "`{name}` is keyed by {key}, but the key here is {k}";
    MapStoreValue { name, val, v }
        "`{name}` holds values of type {val} but the stored value is {v}";
    MapKeyChanged { name, key }
        "`{key}` is moved into `{name}` by this store, but the value changes `{key}` first"
        fix "`{key}.copy()` as the key, so the store takes a value of its own";
    IndexStoreNoContainer { name, other }
        "`{name}[i] = ..` needs an Array, a Map, or a type whose impl declares the `atSet` \
        projection (`fn atSet(modify self, ..) -> modify T`), found {other}";
    ArrayIndexType { i } "array index must be an Int64, found {i}";
    IndexStoreKey { name, key, i } "`{name}[..] = ..` is keyed by {key}, found {i}";
    ElementMismatch { name, elem, v } "`{name}` holds {elem} but the stored value is {v}";
    AssignUnknown { name } "assignment to unknown variable `{name}`";
    FieldAssignUnknown { name } "assignment to field of unknown variable `{name}`";
    IndexAssignUnknown { name } "index-assignment to unknown variable `{name}`";
    ConditionNotBool { word, t } "`{word}` condition must be Bool, found {t}";
    UnknownVariable { name } "unknown variable `{name}`";
    ShrinkFixedArray { op, t }
        "`{op}` is not available on {t}, a fixed-size array (it cannot shrink); use a \
        growable `Array<T>`";
    ShrinkNeedsArray { op, t } "`{op}` needs an `Array<T>`, found {t}";
    DuplicateArm { v } "duplicate `{v}` arm";
    MissingVariant { v } "`match` is missing variant `{v}`";
    MissingLiteral { v } "`match` is missing `{v}`";
    WildListed { v } "`_` cannot stand for a value that can be listed: write an arm for `{v}`";
    MatchOpen { sty, v }
        "the values of {sty} cannot be listed, so this `match` needs an arm `{v}`";
}
