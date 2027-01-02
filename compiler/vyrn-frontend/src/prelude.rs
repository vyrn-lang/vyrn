//! The builtin table: one [`Builtin`] row per builtin, keyed by the name a
//! call site carries (`@push`, `@pop` and the other `@` names are unlexable
//! internal spellings). A builtin's contract is an `ast::Function`. A parameter's
//! capability says whether the argument is read, modified or consumed; a body
//! yielding [`ELEM`] of a parameter says the result lends; the return type is
//! what the declared reading puts on a binding. A parameter spelled `Unit` is
//! inert (a union or a type name no signature spells), and so is a lending
//! row's result; [`returns`] skips a lending row. A bound
//! ([`DECODABLE`], `Show`) states a rule about a type argument.
//! `value` and `@list` allocate but have no contract, because their
//! result type is one no signature spells.

use crate::ast::{
    Bounded, Capability, Expr, Function, Head, Intrinsic, Param, Program, ProtocolDecl, Stmt, Type,
    TypeDecl, TypeParam,
};
use crate::core::check::Flow;
use crate::effects::Effect;
use crate::layout::Leaf;
use crate::project::ELEM;
use crate::rules::{rule, Rule};
use std::sync::OnceLock;

mod built_in;
mod functions;
#[rustfmt::skip]
pub mod layouts;
mod limits;
mod methods;
mod protocols;
mod resizes;

/// The declaration std states a `where` on its parameters with for the built-in
/// type `k`, or `None` where it states none.
pub fn stated(k: crate::ast::Intrinsic) -> Option<&'static TypeDecl> {
    // Each is read at its first use, so a program pays for the types it names.
    static READ: [OnceLock<TypeDecl>; limits::LIMITS.len()] =
        [const { OnceLock::new() }; limits::LIMITS.len()];
    let at = limits::LIMITS.iter().position(|(n, _)| *n == k.name())?;
    Some(READ[at].get_or_init(|| {
        let tokens = crate::lexer::lex(limits::LIMITS[at].1).expect("std's declaration lexes");
        let program = crate::parser::parse(tokens).expect("std's declaration parses");
        // The types every program has come after the row's own.
        let mut decls = program.type_decls.into_iter();
        (decls.find(|d| d.name == k.name())).expect("a row declares its type")
    }))
}

/// The declaration of the built-in type `name` with its `where`, as std writes it:
/// `UInt<N: UInt32> where N == 8 || ..`. `None` where it states none.
pub fn stated_text(name: &str) -> Option<String> {
    let (_, d) = limits::LIMITS.iter().find(|(n, _)| *n == name)?;
    let (head, clause) = d.strip_prefix("type ")?.split_once(" = Int64")?;
    Some([head, clause].concat())
}

/// The language's prelude, as Vyrn source. Embedded so a bare file with no
/// std root still gets these declarations.
const PRELUDE_SRC: &str = include_str!("prelude.vyrn");

/// The prelude's text, which the editor shows as a read-only document.
pub fn source() -> &'static str {
    PRELUDE_SRC
}

/// The `file` of a prelude declaration's symbol: no path, so a host maps it to
/// its own document of [`source`].
pub const FILE: &str = "<prelude>";

/// The prelude, parsed once.
fn prelude() -> &'static Program {
    static PRELUDE: OnceLock<Program> = OnceLock::new();
    PRELUDE.get_or_init(|| section(PRELUDE_SRC.split(GEN_SECTION).next().unwrap_or_default()))
}

/// The types one section of the prelude declares.
fn section(text: &str) -> Program {
    let tokens = crate::lexer::lex(text).expect("the prelude lexes");
    let (mut program, errors) = crate::parser::parse_bare(tokens);
    assert!(
        errors.is_empty(),
        "the prelude does not parse: {}",
        errors[0].render()
    );
    for t in &mut program.type_decls {
        t.line = 0;
    }
    program
}

/// The first words of the section of [`gen_record`]'s declarations.
const GEN_SECTION: &str = "// The records only a generator reads.";

/// The declaration of the record `name` that only generation makes or reads, such as
/// what `lex` answers. No program holds it, so one that does not name it pays nothing.
pub fn gen_record(name: &str) -> Option<&'static TypeDecl> {
    static RECORDS: OnceLock<Vec<TypeDecl>> = OnceLock::new();
    let records = RECORDS.get_or_init(|| {
        let types = &PRELUDE_SRC[..protocols::SECTION];
        let (_, text) = types.split_once(GEN_SECTION).expect("the section");
        section(text).type_decls
    });
    records.iter().find(|d| d.name == name)
}

/// Whether [`gen_record`] declares `name`.
pub fn is_gen_record(name: &str) -> bool {
    gen_record(name).is_some()
}

/// Returns the types the compiler puts into every program, the ones builtin
/// rows name (`Value`, `Schema`, `ModuleInterface`, ...). Each carries line 0,
/// which is how `loader::is_injected` and the editor's symbol index recognise
/// one.
pub fn type_decls() -> &'static [TypeDecl] {
    &prelude().type_decls
}

/// For each type that brings a runtime function ([`crate::loader::brings`]) and that a prelude
/// type holds, the names that bring a value of it: the prelude types that hold it, themselves or through another
/// one, and the builtins that answer one of those.
pub fn holders() -> &'static [Holders] {
    static HOLDERS: OnceLock<Vec<Holders>> = OnceLock::new();
    HOLDERS.get_or_init(|| holders_of(type_decls(), builtins(), &crate::loader::brings))
}

/// A row of [`holders`]: the type, and the names.
type Holders = (&'static str, Vec<&'static str>);

fn holders_of(
    decls: &'static [TypeDecl],
    builtins: &'static [Builtin],
    brings: &dyn Fn(&str) -> bool,
) -> Vec<Holders> {
    let mut heads: Vec<&'static str> = Vec::new();
    for d in decls {
        crate::types::walk_type(&d.base, &mut |t| {
            heads.extend(t.called_head().filter(|h| brings(h) && !heads.contains(h)));
        });
    }
    let holds = |ty: &Type, head: &str, names: &[&str]| {
        let mut found = false;
        crate::types::walk_type(ty, &mut |t| {
            let named = crate::types::decl_name(t).is_some_and(|n| names.contains(&n));
            found |= named || t.called_head() == Some(head);
        });
        found
    };
    let names = |head| {
        let mut names: Vec<&'static str> = Vec::new();
        loop {
            let before = names.len();
            for d in decls {
                if !names.contains(&d.name.as_str()) && holds(&d.base, head, &names) {
                    names.push(&d.name);
                }
            }
            if names.len() == before {
                break;
            }
        }
        let answers = |b: &&Builtin| (b.sig.iter()).any(|f| holds(&f.ret, "", &names));
        let calls: Vec<_> = builtins.iter().filter(answers).map(|b| b.name).collect();
        names.extend(calls);
        (head, names)
    };
    heads.into_iter().map(names).collect()
}

/// The declaration of `name` where it is a type every program names
/// without an import though a std module declares it: `String`, a refinement
/// type over `Array<UInt8>`. The link drops the home's own copy, so no pass
/// reads a program's declaration of it. Parsed from the home's declaration
/// line on the first ask.
pub fn ambient_type(name: &str) -> Option<&'static TypeDecl> {
    static DECL: OnceLock<TypeDecl> = OnceLock::new();
    let decl = || {
        let home = include_str!("../../../std/strings.vyrn");
        let head = format!("export type {} = ", crate::ast::STRING);
        let line = (home.lines().find(|l| l.starts_with(&head))).expect("the home declares it");
        let tokens = crate::lexer::lex(line).expect("the declaration lexes");
        let (program, errors) = crate::parser::parse_bare(tokens);
        assert!(errors.is_empty(), "the declaration parses");
        (program.type_decls.into_iter().next()).expect("one declaration")
    };
    (name == crate::ast::STRING).then(|| DECL.get_or_init(decl))
}

/// The members of the role impls (`impl FromString for String`) an ambient
/// type's home writes, each with its protocol and type key. A program that
/// never loads the home, or loads it cut of its bodies, still reads them, so
/// a literal of the type needs no load to know what builds it. Parsed from the
/// home's impl blocks on the first ask.
pub fn ambient_members() -> &'static [(&'static str, &'static str, Function)] {
    static MEMBERS: OnceLock<Vec<(&'static str, &'static str, Function)>> = OnceLock::new();
    MEMBERS.get_or_init(|| {
        let home: &'static str = include_str!("../../../std/strings.vyrn");
        let mut out = Vec::new();
        let mut lines = home.lines();
        while let Some(l) = lines.next() {
            let Some((role, ty)) = (l.strip_prefix("impl "))
                .and_then(|r| r.strip_suffix(" {"))
                .and_then(|r| r.split_once(" for "))
            else {
                continue;
            };
            if !plays_role(role) || ambient_type(ty).is_none() {
                continue;
            }
            let mut block = vec![l];
            block.extend(lines.by_ref().take_while(|l| *l != "}"));
            block.push("}");
            let tokens = crate::lexer::lex(&block.join("\n")).expect("the impl lexes");
            let (program, errors) = crate::parser::parse_bare(tokens);
            assert!(errors.is_empty(), "the impl parses");
            for im in program.impls {
                out.extend(im.methods.into_iter().map(|f| (role, ty, f)));
            }
        }
        out
    })
}

/// Returns the protocols the compiler gives a meaning (`Show`, `Owned`, ...)
/// that `declared`, a program's protocols, does not replace by name, parsing
/// each on its first ask. None enters a program: the checker reads one as the
/// declaration an impl of that name conforms to, and every module reaches its
/// methods.
pub fn protocols<'a>(declared: &'a [ProtocolDecl]) -> impl Iterator<Item = &'a ProtocolDecl> {
    (0..PROTOCOLS.len())
        .filter(|&i| !declared.iter().any(|d| d.name == PROTOCOLS[i].name))
        .map(|i| -> &'a ProtocolDecl { protocol(i) })
}

/// A prelude protocol as the compiler reads it without a parse. A test writes
/// [`PROTOCOLS`] from the prelude's protocol section, in its order.
pub struct Protocol {
    pub name: &'static str,
    /// [`ProtocolDecl::requires`].
    pub requires: &'static [&'static str],
    /// [`ProtocolDecl::assoc`]: each name and its default.
    pub assoc: &'static [(&'static str, Option<Ty>)],
    /// [`ProtocolDecl::is_ctor`] of the parsed protocol.
    pub ctor: bool,
    pub members: &'static [Member],
    /// What each field owes an implied impl ([`crate::implied`]); `None`
    /// where none is implied.
    implied: Option<&'static [&'static str]>,
    line: usize,
}

/// One member's signature, as [`crate::ast::MethodSig`] holds it.
pub struct Member {
    pub name: &'static str,
    /// Its `///`, a paragraph on one line; empty where it has none.
    pub doc: &'static str,
    /// The receiver's capability and, where the member writes one, its type
    /// (`self: Self<A>`); `None` for a static member.
    recv: Option<(Capability, Option<Ty>)>,
    /// The member's own type parameters, `map<A, B>`: each name, its kind (a
    /// constructor `G<_>`, a constant `N: UInt32`), and its bounds.
    binder: &'static [(&'static str, crate::ast::Kind, &'static [&'static str])],
    params: &'static [(&'static str, Ty, Capability)],
    ret: Ty,
    /// `Some` for a projection.
    pub result_cap: Option<Capability>,
    line: usize,
}

/// A type a prelude signature spells: one with no name in it, a declared
/// type by its name, a type parameter or an associated type, a constructor
/// parameter applied (`Self<A>`), a function type, the implementer, an array
/// or an array of a constant length.
pub enum Ty {
    Of(Type),
    Named(&'static str),
    Param(&'static str),
    App {
        head: &'static str,
        args: &'static [Ty],
    },
    Fn {
        params: &'static [Ty],
        ret: &'static Ty,
    },
    /// A bare `Self`: the implementing type.
    Implementer,
    Array(&'static Ty),
    /// A declared type at type arguments: `Validation<T>`.
    Declared {
        head: &'static str,
        args: &'static [Ty],
    },
    /// `Array<elem, len>`, where `len` is a constant of the member's binder.
    Inline {
        elem: &'static Ty,
        len: &'static str,
    },
}

impl Ty {
    fn ty(&self) -> Type {
        match self {
            Ty::Of(t) => t.clone(),
            Ty::Named(n) => Type::Named((*n).into()),
            Ty::Param(n) => Type::Param((*n).into()),
            Ty::App { head, args } => Type::App(
                Head::Param((*head).into()),
                args.iter().map(|a| crate::ast::Arg::Type(a.ty())).collect(),
            ),
            Ty::Fn { params, ret } => {
                Type::Fn(params.iter().map(Ty::ty).collect(), Box::new(ret.ty()))
            }
            Ty::Implementer => Type::Named(crate::ast::SELF.into()),
            Ty::Array(e) => Type::array(e.ty()),
            Ty::Declared { head, args } => Type::app(*head, args.iter().map(Ty::ty)),
            Ty::Inline { elem, len } => {
                let len = crate::ast::Arg::Const(crate::ast::Norm::param(*len));
                let elem = crate::ast::Arg::Type(elem.ty());
                Type::App(Head::Intrinsic(Intrinsic::ArrayN), [elem, len].into())
            }
        }
    }

    /// The type where `me` is the implementer.
    pub fn of<'a>(&self, me: &'a Type) -> std::borrow::Cow<'a, Type> {
        match self {
            Ty::Implementer => std::borrow::Cow::Borrowed(me),
            t => std::borrow::Cow::Owned(crate::types::with_self(t.ty(), me)),
        }
    }
}

/// The prelude's protocols; `tests::the_protocol_table_is_fresh` writes it.
pub use protocols::PROTOCOLS;

/// The derivations the prelude protocol `name` states ([`crate::ast::Derive`]),
/// from a parse of its declaration alone on the first ask: only a program with
/// an impl that writes no members asks.
pub fn derives(name: &str) -> &'static [crate::ast::Derive] {
    static PARSED: [OnceLock<Vec<ProtocolDecl>>; protocols::COUNT] =
        [const { OnceLock::new() }; protocols::COUNT];
    let Some(i) = PROTOCOLS.iter().position(|p| p.name == name) else {
        return &[];
    };
    let parsed = PARSED[i].get_or_init(|| {
        let line = PROTOCOLS[i].line - 1;
        let start = (PRELUDE_SRC.split_inclusive('\n').take(line)).map(str::len);
        let text = &PRELUDE_SRC[start.sum()..];
        let text = text.split("\n}\n").next().unwrap_or_default();
        let tokens = crate::lexer::lex(&format!("{text}\n}}\n")).expect("the prelude lexes");
        crate::parser::parse_bare(tokens).0.protocols
    });
    parsed.first().map_or(&[], |p| &p.derives[..])
}

/// The protocols each field of a type implements where the prelude protocol
/// `name` is implied for it; `None` where it never is.
pub fn implied(name: &str) -> Option<&'static [&'static str]> {
    PROTOCOLS.iter().find(|p| p.name == name)?.implied
}

/// Returns `PROTOCOLS[i]`'s declaration, built from the table on its first
/// ask, so a compile builds only the protocols its program names and parses
/// none.
pub fn protocol(i: usize) -> &'static ProtocolDecl {
    static DECLS: [OnceLock<ProtocolDecl>; protocols::COUNT] =
        [const { OnceLock::new() }; protocols::COUNT];
    DECLS[i].get_or_init(|| {
        let p = &PROTOCOLS[i];
        let methods = (p.members.iter())
            .map(|m| crate::ast::MethodSig {
                name: m.name.to_string(),
                doc: (!m.doc.is_empty()).then(|| m.doc.to_string()),
                recv: (m.recv.as_ref()).map(|(cap, ty)| crate::ast::Receiver {
                    cap: *cap,
                    ty: ty.as_ref().map(Ty::ty),
                }),
                type_params: (m.binder.iter())
                    .map(|(n, kind, _)| TypeParam {
                        kind: kind.clone(),
                        ..TypeParam::ty(*n)
                    })
                    .collect(),
                type_bounds: (m.binder.iter())
                    .filter(|(_, _, bs)| !bs.is_empty())
                    .map(|(n, _, bs)| {
                        (
                            n.to_string(),
                            bs.iter().map(|b| Bounded::plain(*b)).collect(),
                        )
                    })
                    .collect(),
                params: m.params.iter().map(|(_, t, _)| t.ty()).collect(),
                names: m.params.iter().map(|(n, ..)| n.to_string()).collect(),
                param_caps: m.params.iter().map(|&(.., c)| c).collect(),
                param_effects: vec![None; m.params.len()],
                ret: m.ret.ty(),
                result_cap: m.result_cap,
                clause: None,
                effects: Vec::new(),
                line: m.line,
            })
            .collect();
        ProtocolDecl {
            name: p.name.to_string(),
            exported: false,
            export_to: Default::default(),
            module: None,
            doc: None,
            requires: p.requires.iter().map(|r| r.to_string()).collect(),
            assoc: (p.assoc.iter())
                .map(|(a, d)| (a.to_string(), d.as_ref().map(Ty::ty)))
                .collect(),
            sizes: Vec::new(),
            consts: Vec::new(),
            methods,
            theorems: Vec::new(),
            derives: Vec::new(),
            operators: Vec::new(),
            line: p.line,
        }
    })
}

/// Returns the index in [`PROTOCOLS`] of the prelude protocol `name` that
/// `declared` does not replace.
pub fn protocol_named(declared: &[ProtocolDecl], name: &str) -> Option<usize> {
    (PROTOCOLS.iter().position(|p| p.name == name))
        .filter(|_| !declared.iter().any(|d| d.name == name))
}

/// The declaration `name` answers to: the program's own, else the prelude's.
pub fn declared_or<'a>(declared: &'a [ProtocolDecl], name: &str) -> Option<&'a ProtocolDecl> {
    (declared.iter().find(|d| d.name == name))
        .or_else(|| protocol_named(declared, name).map(|i| -> &'a ProtocolDecl { protocol(i) }))
}

/// The bounds that the prelude's protocol members called `name` put on their own type
/// parameters: `Zip` for `traverse<G<_>: Zip, A, B>`.
pub fn member_bounds(name: &str) -> impl Iterator<Item = &'static str> + '_ {
    (PROTOCOLS.iter())
        .flat_map(|p| p.members)
        .filter(move |m| m.name == name)
        .flat_map(|m| m.binder)
        .flat_map(|(_, _, bounds)| *bounds)
        .copied()
}

/// The [`TYPE_HOMES`] types that implement the prelude's constructor protocol `name`:
/// those whose home has each of its members that takes a receiver.
pub fn implementers(name: &str) -> impl Iterator<Item = &'static str> + '_ {
    let members = (PROTOCOLS.iter())
        .find(|p| p.ctor && p.name == name)
        .map(|p| p.members);
    let has = |t: &'static str| {
        move |m: &Member| m.recv.is_none() || TYPE_HOME_FNS.binary_search(&(t, m.name)).is_ok()
    };
    let types = TYPE_HOMES.iter().map(|(t, _)| *t);
    types.filter(move |t| members.is_some_and(|ms| ms.iter().all(has(t))))
}

/// Whether a prelude protocol `declared` does not replace declares the method
/// `name`, a member that is not a projection.
pub fn protocol_declares(declared: &[ProtocolDecl], name: &str) -> bool {
    (PROTOCOLS.iter())
        .filter(|p| !declared.iter().any(|d| d.name == p.name))
        .any(|p| (p.members.iter()).any(|m| m.name == name && m.result_cap.is_none()))
}

/// Each protocol a built-in type implements in its std home, as `(protocol,
/// home key)` ([`crate::types::home_key`]): an impl whose members are
/// `intrinsic fn`, which the link drops. A test writes the table from std,
/// so no compile parses those impls.
pub use built_in::BUILT_IN;

/// One part of a built-in type's run-time layout, as its `intrinsic type`
/// declaration states the field ([`layouts`]): one scalar, so many of one, or the
/// type's elements stored in place. An address is `std/runtime/memory`'s `Addr`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutPart {
    Addr,
    Addrs(usize),
    One(Leaf),
    Many(Leaf, usize),
    Inline,
}

/// Whether the language gives `ty` a method `name`: a protocol that declares
/// one has a built-in impl for it.
pub fn gives(ty: &Type, name: &str) -> bool {
    given_by(&[], ty, name).is_some()
}

/// The protocol by which the language gives `ty` a method `name` ([`gives`]), of those
/// `declared`, a program's protocols, does not replace by name.
pub fn given_by(declared: &[ProtocolDecl], ty: &Type, name: &str) -> Option<&'static str> {
    let method = |m: &Member| m.name == name && m.result_cap.is_none();
    (PROTOCOLS.iter())
        .find(|p| p.members.iter().any(method) && built_in(p.name, ty))
        .filter(|p| !declared.iter().any(|d| d.name == p.name))
        .map(|p| p.name)
}

/// Whether std/types/builtins implements `protocol` for the built-in type `ty`, as
/// [`BUILT_IN`] states. It allocates nothing past its first call, so a checker
/// arm may ask it.
pub fn built_in(protocol: &str, ty: &Type) -> bool {
    static HELD: OnceLock<crate::hash::QuickMap<(&str, &str), ()>> = OnceLock::new();
    let held = HELD.get_or_init(|| BUILT_IN.iter().map(|&row| (row, ())).collect());
    crate::types::built_in_key(ty).is_some_and(|k| held.contains_key(&(protocol, k)))
}

/// A key or an item of a built-in container's `at` or `atSet`, as its impl
/// in std/types/builtins spells it: a type with no name, the receiver's `i`th type
/// argument, or an `Option` of it.
pub enum Part {
    Of(Type),
    Arg(usize),
    OptionOf(usize),
}

impl Part {
    /// The part under the receiver `ty`, whose type arguments `Arg` reads.
    pub fn of(&self, ty: &Type) -> Type {
        self.with(|i| ty.children().nth(i).cloned())
    }

    /// [`Part::of`] on a receiver the caller owns: it moves the argument out
    /// and leaves `Type::Err`, so a `Map`'s key and value are not cloned. Two
    /// parts of one receiver read distinct arguments.
    pub fn take(&self, ty: &mut Type) -> Type {
        self.with(|i| (ty.children_mut().nth(i)).map(|a| std::mem::replace(a, Type::Err)))
    }

    fn with(&self, mut arg: impl FnMut(usize) -> Option<Type>) -> Type {
        let mut arg = |i: usize| arg(i).unwrap_or(Type::Err);
        match self {
            Part::Of(t) => t.clone(),
            Part::Arg(i) => arg(*i),
            Part::OptionOf(i) => Type::option(arg(*i)),
        }
    }

    /// Whether a key of this part names an entry, which a read answers as an
    /// `Option` and a store inserts: it is a type argument. Any other key is
    /// an offset.
    pub fn names_entry(&self) -> bool {
        matches!(self, Part::Arg(_))
    }
}

/// The `at` of std/types/builtins' `Index` impls and the `atSet` of its
/// `IndexStore` impls, as `(protocol, home key, key, item)`; the test that
/// writes [`BUILT_IN`] writes it.
pub use built_in::KEYED;

/// The key and the item of `x[k]` on the built-in type `ty`, as std/types/builtins'
/// `at` (`Index`) or `atSet` (`IndexStore`) states them; `None` where it does
/// not implement `role` for `ty`. It allocates nothing.
pub fn keyed(role: Role, ty: &Type) -> Option<(&'static Part, &'static Part)> {
    let key = crate::types::built_in_key(ty)?;
    (KEYED.iter())
        .find(|r| r.0 == role.name() && r.1 == key)
        .map(|(_, _, k, i)| (k, i))
}

/// Whether `x[k]` on `ty` names an entry, as a `Map`'s does, not an offset.
pub fn by_entry(ty: &Type) -> bool {
    keyed(Role::Index, ty).is_some_and(|(k, _)| k.names_entry())
}

/// A protocol the compiler gives a meaning, by its place in the prelude's
/// protocol section, as a sum's variant is read by its tag
/// (`crate::sums`). Its name and its members' names are the prelude's.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    Owned,
    MustUse,
    Scoped,
    Show,
    Hashable,
    Fallible,
    Copy,
    Index,
    IndexStore,
    Iterate,
    Length,
    Eq,
    Ord,
    Add,
    Sub,
    Mul,
    FromString,
    Bytes,
    FromNat,
    Contains,
    Lanes,
    FromItems,
    FromArray,
}

/// The roles whose members the language calls where no body spells them: a
/// release, a rendering, a hash, `?`, a copy, an index, a `for`, a length
/// fact, a literal, a key probe. `MustUse` and `Scoped` have no members, and a program reaches `Bytes`'s members by name.
const UNSPELLED: [Role; 15] = [
    Role::Owned,
    Role::Show,
    Role::Hashable,
    Role::Fallible,
    Role::Copy,
    Role::Index,
    Role::IndexStore,
    Role::Iterate,
    Role::Length,
    Role::FromString,
    Role::FromNat,
    Role::Contains,
    Role::Lanes,
    Role::FromItems,
    Role::FromArray,
];

/// The roles an array literal is a value of a type by: of any length, and of the one the type has.
pub const FROM_LITERAL: [Role; 2] = [Role::FromItems, Role::FromArray];

/// Whether `name` is the protocol of a role in [`UNSPELLED`] or of an
/// operator, whose member a body calls without its name.
pub fn plays_role(name: &str) -> bool {
    UNSPELLED.iter().any(|r| r.name() == name) || OPERATORS.iter().any(|o| o.protocol == name)
}

/// Whether a bound `held` grants `wanted`: it is `wanted`, or a protocol it
/// requires grants it (`protocol Ord: Eq`), read from `declared`, else from
/// the prelude. A chain longer than every protocol is a cycle and grants
/// nothing more.
pub fn grants(declared: &[ProtocolDecl], held: &str, wanted: &str) -> bool {
    fn go(declared: &[ProtocolDecl], held: &str, wanted: &str, fuel: usize) -> bool {
        if held == wanted {
            return true;
        }
        let Some(fuel) = fuel.checked_sub(1) else {
            return false;
        };
        required(declared, held).any(|r| go(declared, r, wanted, fuel))
    }
    go(declared, held, wanted, declared.len() + PROTOCOLS.len())
}

/// The protocols the protocol `name` requires in its own header, in order.
pub fn required<'a>(declared: &'a [ProtocolDecl], name: &str) -> impl Iterator<Item = &'a str> {
    let own = declared.iter().find(|d| d.name == name);
    let row = (PROTOCOLS.iter().find(|p| p.name == name)).filter(|_| own.is_none());
    (own.into_iter()
        .flat_map(|d| d.requires.iter().map(String::as_str)))
    .chain(row.into_iter().flat_map(|p| p.requires.iter().copied()))
}

/// Whether the protocol `name`, or one it requires, declares an associated
/// type, so an impl of it may fix one apart from its default.
pub fn fixes_any(declared: &[ProtocolDecl], name: &str) -> bool {
    fn go(declared: &[ProtocolDecl], name: &str, fuel: usize) -> bool {
        let Some(fuel) = fuel.checked_sub(1) else {
            return false;
        };
        let own = match declared.iter().find(|d| d.name == name) {
            Some(d) => !d.assoc.is_empty(),
            None => {
                (PROTOCOLS.iter().find(|p| p.name == name)).is_some_and(|p| !p.assoc.is_empty())
            }
        };
        own || required(declared, name).any(|r| go(declared, r, fuel))
    }
    go(declared, name, declared.len() + PROTOCOLS.len())
}

/// An operator and the protocol member it calls on a type that implements the
/// protocol, as the prelude's `operator a > b => b.less(a)` states it: whether
/// the call takes the operands swapped, whether its answer is negated, and
/// whether the member writes its answer into its receiver (`modify self`).
#[derive(Debug, PartialEq, Eq)]
pub struct Operator {
    pub sign: crate::ast::Sign,
    pub protocol: &'static str,
    pub member: &'static str,
    pub swap: bool,
    pub negate: bool,
    pub in_place: bool,
}

impl Operator {
    /// Whether it asks a question of its operands, as `==` and `<` do, and
    /// computes no value from them.
    pub fn compares(&self) -> bool {
        matches!(self.sign, crate::ast::Sign::Bin(op) if op.compare().is_some())
    }
}

/// The second operand and the answer of the member `o` calls where each
/// associated type is its default. `None` where `declared` replaces the
/// protocol, or the member names a type with no default.
pub fn at_defaults(
    declared: &[ProtocolDecl],
    o: &Operator,
) -> Option<(Option<&'static Ty>, &'static Ty)> {
    let p = &PROTOCOLS[protocol_named(declared, o.protocol)?];
    let m = p.members.iter().find(|m| m.name == o.member)?;
    let read = |t: &'static Ty| match t {
        Ty::Param(a) => (p.assoc.iter().find(|(n, _)| n == a))?.1.as_ref(),
        t => Some(t),
    };
    let operand = match m.params.first() {
        Some((_, t, _)) => Some(read(t)?),
        None => None,
    };
    Some((operand, read(&m.ret)?))
}

/// The prelude's operators, which [`PROTOCOLS`]'s test writes beside them.
pub use protocols::OPERATORS;

/// The row of [`OPERATORS`] that answers `sign` with a new value; `None` for an operator no protocol
/// states, as `&&` is.
pub fn operator(sign: crate::ast::Sign) -> Option<&'static Operator> {
    OPERATORS.iter().find(|o| o.sign == sign && !o.in_place)
}

/// The row of [`OPERATORS`] that answers `sign` in its first operand's place.
pub fn in_place(sign: crate::ast::Sign) -> Option<&'static Operator> {
    OPERATORS.iter().find(|o| o.sign == sign && o.in_place)
}

/// The operator that is `protocol`'s member `member` as written: `Add`'s `add`
/// is `+`, `Ord`'s `less` is `<`.
pub fn member_operator(protocol: &str, member: &str) -> Option<crate::ast::Sign> {
    (OPERATORS.iter())
        .find(|o| !o.swap && !o.negate && o.protocol == protocol && o.member == member)
        .map(|o| o.sign)
}

/// Whether `member` is the member of some operator.
pub fn operates(member: &str) -> bool {
    OPERATORS.iter().any(|o| o.member == member)
}

/// `Length`'s member, as a constant a pattern can name: the field a fact
/// about a container's size reads (`x.length`).
pub const LENGTH: &str = "length";

/// `Bytes`'s `byteLength`, as a constant a pattern can name: a `String`'s
/// length (`s.byteLength`).
pub const BYTE_LENGTH: &str = "byteLength";

/// Whether `part` names a length: [`LENGTH`] or [`BYTE_LENGTH`].
/// A core place and a clause operand carry no type, so the word decides.
pub fn is_length(part: &str) -> bool {
    measured_by(part).is_some()
}

/// The protocol whose member the length `part` reads: `Length` or `Bytes`.
pub fn measured_by(part: &str) -> Option<Role> {
    match part {
        LENGTH => Some(Role::Length),
        BYTE_LENGTH => Some(Role::Bytes),
        _ => None,
    }
}

impl Role {
    /// The protocol's name: `Show`.
    pub fn name(self) -> &'static str {
        PROTOCOLS[self as usize].name
    }

    /// The name of its `i`th member, in declaration order: `Show`'s 0 is `toString`.
    pub fn member(self, i: usize) -> &'static str {
        PROTOCOLS[self as usize].members[i].name
    }

    /// The declaration of its `i`th member.
    pub fn declares(self, i: usize) -> &'static crate::ast::MethodSig {
        &protocol(self as usize).methods[i]
    }
}

/// One seeded signature. `place` is empty for a row that allocates its result;
/// for a lending row it is the argument list of the [`ELEM`] the body yields
/// (a parameter name or a decimal literal), so `["self", "i"]` is `a[i]`.
fn row(
    name: &str,
    type_params: &[&str],
    params: &[(&str, Capability, Type)],
    ret: Type,
    place: &[&str],
) -> Function {
    Function {
        type_params: type_params.iter().map(|s| TypeParam::ty(*s)).collect(),
        ..Function::synth(
            name,
            params
                .iter()
                .map(|(n, c, t)| Param {
                    capability: *c,
                    ..Param::synth(*n, t.clone())
                })
                .collect(),
            ret,
            match place.is_empty() {
                true => Vec::new(),
                false => vec![Stmt::ret(
                    Expr::call(
                        ELEM,
                        place
                            .iter()
                            .map(|a| match a.parse::<i64>() {
                                Ok(n) => Expr::int(n),
                                Err(_) => Expr::var(*a, 0),
                            })
                            .collect(),
                        0,
                    ),
                    0,
                )],
            },
        )
    }
}

/// The bound "JSON can decode into this type" (`crate::codec::decodable`), on
/// `fromJson`. Unlexable, so no program can declare or name it; its refusal
/// names the offending part of the type.
pub const DECODABLE: &str = "@Decodable";

/// The home module of each type std homes, by type key
/// ([`crate::types::home_key`]): the std module that declares it `export
/// intrinsic type`, or declares it `export type` and writes a constructor
/// protocol's impl for it, which `build.rs` reads from the std tree the
/// compiler is built from. Its `impl T { .. }` declares the functions `T.f(..)` and
/// `x.f(..)` call ([`TYPE_HOME_FNS`]). A declared type's home is the module that
/// declares it. A home links on a mention ([`home_links_on_mention`]).
pub static TYPE_HOMES: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/type_homes.rs"));

/// Each [`TYPE_HOMES`] type its home declares `export type`, sorted.
static TYPE_HOME_NAMED: &[&str] = include!(concat!(env!("OUT_DIR"), "/type_home_named.rs"));

/// The type of the elements of the column `field` of the built-in type `ty`, which its
/// layout states as `field: Addr<V>` ([`layouts::COLUMNS`]). Only the type's home names one,
/// as `self.field.nth(i)`, and no test guards the position.
pub fn column<'a>(ty: &'a Type, field: &str) -> Option<&'a Type> {
    let Type::App(Head::Intrinsic(head), args) = ty else {
        return None;
    };
    let (.., arg) = (layouts::COLUMNS.iter()).find(|(t, f, _)| *t == head.name() && *f == field)?;
    match args.get(*arg)? {
        crate::ast::Arg::Type(t) => Some(t),
        _ => None,
    }
}

/// Whether a mention links the home of the [`TYPE_HOMES`] type `t`: a program
/// may hold a value of it with no import. An import names any other declared
/// type (`Response`), so its home is loaded wherever a value of it is, and a
/// dot call on another type (`text.bytes()`) loads nothing.
pub fn home_links_on_mention(t: &str) -> bool {
    TYPE_HOME_NAMED.binary_search(&t).is_err()
        || crate::sums::named(t).is_some()
        || ambient_type(t).is_some()
}

/// Each function of an `impl T { .. }` of a [`TYPE_HOMES`] module, as `(type
/// key, name)`, sorted: a dot call that spells the name links the home.
pub static TYPE_HOME_FNS: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/type_home_fns.rs"));

fn bounded(mut f: Function, tp: &str, bound: &str) -> Function {
    f.type_bounds
        .insert(tp.to_string(), vec![Bounded::plain(bound)]);
    f
}

/// A receiver shape the editor's member completion offers builtins on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    Array,
    ArrayN,
    BoundedArray,
    Map,
    Str,
    /// A number or a `Bool`.
    Scalar,
    Record,
    Enum,
}

impl Shape {
    /// The shape of a receiver of type `ty`, or `None` for a type no builtin
    /// method is offered on.
    pub fn of(ty: &Type) -> Option<Shape> {
        Some(match ty {
            ref arr_ty if let Some(_) = arr_ty.array_of() => Shape::Array,
            Type::App(Head::Intrinsic(Intrinsic::ArrayN), _) => Shape::ArrayN,
            Type::App(Head::Intrinsic(Intrinsic::BoundedArray), _) => Shape::BoundedArray,
            Type::App(Head::Intrinsic(Intrinsic::Map), _) => Shape::Map,
            ref t if t.is_string() => Shape::Str,
            t if t.is_scalar() => Shape::Scalar,
            Type::Record(_) => Shape::Record,
            Type::Enum(_) => Shape::Enum,
            _ => return None,
        })
    }
}

/// A call's shape map: for each position of the array the call leaves, the
/// position of its receiver it reads, and the positions it writes from
/// another operand. The length a pass that removes a bounds check carries
/// across the call (obligation O3) follows from it, except where the
/// builtin's declaration states it ([`resizes`]), and the class of position
/// map the provenance analysis composes follows from it. Every other operand is
/// read, so it keeps its length and its elements. A call reads it through
/// [`shape_map`].
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ShapeMap {
    /// States nothing, so a pass forgets what it knew.
    #[default]
    Unknown,
    /// Each position reads itself, and operand `k` follows the last.
    Pushes(usize),
    /// Each position reads itself, and operand `k`'s elements follow, in
    /// order.
    Appends(usize),
    /// Each position but the last reads itself; an empty receiver stays
    /// empty.
    DropsLast,
    /// Each position but the last reads itself, except the one operand `k`
    /// names, which reads the last. An empty receiver traps.
    SwapsOut(usize),
    /// Each position reads itself, except one, which operand `k` replaces.
    Writes(usize),
    /// Each position reads itself, except those the call fills from no single operand.
    Fills,
    /// No position stays.
    Empties,
    /// Each position reads the same position of operand `k`, for each of its
    /// positions: `0` keeps the receiver's.
    Copies(usize),
}

impl ShapeMap {
    /// The shape map a clause's [`Flow`] states of the receiver, operand 0.
    fn of(flow: Flow) -> Option<ShapeMap> {
        match flow {
            Flow::Extend { from: 0, elem } => Some(ShapeMap::Pushes(elem)),
            Flow::Truncate { arr: 0 } => Some(ShapeMap::DropsLast),
            Flow::Copy { from } | Flow::Same { from } => Some(ShapeMap::Copies(from)),
            Flow::Empty => Some(ShapeMap::Empties),
            Flow::Append { from: 0, rest } => Some(ShapeMap::Appends(rest)),
            Flow::Write { arr: 0, elem, .. } => Some(ShapeMap::Writes(elem)),
            Flow::SwapOut { arr: 0, at } => Some(ShapeMap::SwapsOut(at)),
            Flow::Extend { .. }
            | Flow::Truncate { .. }
            | Flow::Append { .. }
            | Flow::Write { .. }
            | Flow::SwapOut { .. }
            | Flow::Items { .. } => None,
        }
    }
}

/// The shape map of a call to the builtin `callee` with `args`
/// ([`Builtin::shape_map_at`]).
pub fn shape_map(callee: &str, args: &[(crate::core::Arg, Capability)]) -> ShapeMap {
    builtin(callee).map_or(ShapeMap::Unknown, |row| row.shape_map_at(args.len()))
}

/// One builtin, keyed by the name a call site carries. The checker's contract,
/// the parser's method spelling, the core's [`Spec`], the effect lattice's
/// atom, the loader's route and the editor's completion, hover and colour read
/// this row. `vyrn_codegen::direct` dispatches on the name itself.
#[derive(Default)]
pub struct Builtin {
    /// A type parameter of its declaration and the bound on it that no source can spell.
    needs: Option<(&'static str, &'static str)>,
    pub name: &'static str,
    /// The contract a call is checked against, as a user declaration would
    /// be. Its name is the call's, except `at`, which the call `@at` reaches.
    pub sig: Option<Function>,
    /// The receivers completion offers the method on.
    pub on: &'static [Shape],
    /// What the core states about a call's operands and result.
    pub spec: Option<Spec>,
    pub effect: Option<Effect>,
    /// The reserved spelling of the `std` function a call becomes on a generator host,
    /// with its module's prefix (`loader::RT_MODULES`).
    pub gen_route: Option<&'static str>,
    /// What hover and completion say of it.
    pub says: Option<Says>,
    /// The operand counts a call admits, checked before anything types it.
    pub arity: Option<Arity>,
    /// How the checker types a call's operands and result from this row
    /// alone. `None` for a row typed by its `sig`, by a hand arm, or not
    /// typed as a call.
    pub typed: Option<Typed>,
    /// Whether the result is built afresh: it shares no storage with an
    /// operand ([`crate::movecheck::call_may_forward`]).
    pub fresh: bool,
    /// The index check a call makes of its operands, which a pass that proves
    /// bounds in range may remove.
    pub indexes: Option<Indexes>,
    /// The operand whose elements a call changes in place, for a row with no signature to
    /// say it. Its length stays.
    pub changes: Option<usize>,
    /// The operand whose block the whole result is a copy of, byte for byte, at another
    /// type: a caller that only reads the result may read the operand.
    pub views: Option<usize>,
}

/// What the editor says of a builtin.
#[derive(Clone, Copy)]
pub enum Says {
    /// The signature and doc of the protocol member it is, by its index.
    Member(Role, usize),
    /// The words under the row's own declaration.
    Words(&'static str),
}

/// The operands a builtin indexes with, and the check it makes of them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Indexes {
    /// The element at operand 1 of the receiver.
    Element,
    /// The byte range from operand 1 to operand 2 of a `String`; the
    /// one-operand form copies the whole string and checks nothing.
    Bytes,
    /// The lane at operand 1 of a vector.
    Lane,
    /// The span at operand 1 of the receiver that the call's vector fills.
    Lanes,
}

/// The refusal of an operand found at another type than its parameter's.
type RefuseType = fn(&str, usize, &Type, &Type) -> Rule;

/// The operand counts a row admits and the refusal of any other.
pub struct Arity {
    pub counts: &'static [usize],
    /// The refusal of another count, from the row's name, the first admitted
    /// count and the count found.
    pub refuse: fn(&str, usize, usize) -> Rule,
}

/// A function that `functions.vyrn` declares: what [`functions`] holds of one.
struct Declared {
    name: &'static str,
    type_params: &'static [&'static str],
    params: &'static [(&'static str, Capability, Ty)],
    ret: Ty,
    effect: Option<Effect>,
    /// Its doc, which the editor shows.
    doc: &'static str,
}

/// How the checker types a call's operands and result from its row alone.
pub struct Typed {
    /// Each operand's type, in order. An admitted count below its length
    /// reads a prefix.
    pub params: Vec<Type>,
    pub ret: Type,
    /// The refusal of an operand at another type than its parameter's.
    pub wrong_type: RefuseType,
    /// How many leading operands, already refused (`Err`), make the call
    /// `Err`. A later refused operand is passed, so the call keeps `ret` and
    /// a use of it can be refused too: `render`'s operand and `bytes`'
    /// offsets.
    pub stops: usize,
}

fn panic_arity(_: &str, _: usize, got: usize) -> Rule {
    rule!(PanicArity, got)
}

// The spelling a refusal names is the row's, without the `@` no source can lex.
fn takes_one(n: &str, _: usize, got: usize) -> Rule {
    rule!(TakesOne, name = n.trim_start_matches('@'), got)
}

fn takes_two(n: &str, _: usize, got: usize) -> Rule {
    rule!(TakesTwo, name = n.trim_start_matches('@'), got)
}

fn takes_none(n: &str, _: usize, _: usize) -> Rule {
    rule!(TakesNone, name = n.trim_start_matches('@'))
}

fn panic_type(_: &str, _: usize, _: &Type, t: &Type) -> Rule {
    rule!(PanicType, t)
}

fn b(name: &'static str) -> Builtin {
    Builtin {
        name,
        ..Default::default()
    }
}

impl Builtin {
    /// The row's shape map: what the clause of its declaration in
    /// its home states ([`flows`]), else what [`Builtin::changes`] says, else
    /// [`ShapeMap::Unknown`].
    pub fn shape(&self) -> ShapeMap {
        let mut stated = flows(self.name).iter().filter_map(|f| ShapeMap::of(*f));
        let fills = (self.changes == Some(0)).then_some(ShapeMap::Fills);
        stated.next().or(fills).unwrap_or_default()
    }

    /// [`Builtin::shape`] for a call with `args` operands. It states the
    /// call at its signature's arity; any other arity (`bytes(s, from, to)`)
    /// states nothing.
    pub fn shape_map_at(&self, args: usize) -> ShapeMap {
        match &self.sig {
            Some(f) if f.params.len() != args => ShapeMap::Unknown,
            _ => self.shape(),
        }
    }

    fn sig(self, f: Function) -> Self {
        Builtin {
            sig: Some(f),
            ..self
        }
    }
    /// Offers the row's surface spelling ([`method_surface`]) in completion on
    /// `on`.
    fn on(self, on: &'static [Shape]) -> Self {
        Builtin { on, ..self }
    }
    fn spec(self, s: Spec) -> Self {
        Builtin {
            spec: Some(s),
            ..self
        }
    }
    fn effect(self, e: Effect) -> Self {
        Builtin {
            effect: Some(e),
            ..self
        }
    }
    fn gen_route(self, r: &'static str) -> Self {
        Builtin {
            gen_route: Some(r),
            ..self
        }
    }
    fn says(self, says: Says) -> Self {
        Builtin {
            says: Some(says),
            ..self
        }
    }
    fn takes(self, counts: &'static [usize], refuse: fn(&str, usize, usize) -> Rule) -> Self {
        Builtin {
            arity: Some(Arity { counts, refuse }),
            ..self
        }
    }
    /// Types a call's operands and result from the row. `refuse` is the
    /// refusal of an operand at another type than its parameter's, from the
    /// row's name, the operand's index, the parameter and the type found;
    /// `None` refuses as a call to a declared function does.
    fn typed(self, params: Vec<Type>, ret: Type, wrong_type: Option<RefuseType>) -> Self {
        let stops = params.len();
        let typed = Typed {
            params,
            ret,
            wrong_type: wrong_type
                .unwrap_or(|name, i, pty, aty| rule!(FnValueArgType, name, arg = i + 1, pty, aty)),
            stops,
        };
        Builtin {
            typed: Some(typed),
            ..self
        }
    }
    /// [`Builtin::typed`] of the parameters and the result its declaration states.
    fn typed_as_declared(self, wrong_type: Option<RefuseType>) -> Self {
        let f = functions::declared(self.name).expect("a declared function");
        let params = f.params.iter().map(|(_, _, t)| t.ty()).collect();
        self.typed(params, f.ret.ty(), wrong_type)
    }
    /// The signature, effect and words its declaration in `functions.vyrn` states, if it
    /// has one.
    fn declared(self) -> Self {
        let Some(f) = functions::declared(self.name) else {
            return self;
        };
        let params: Vec<_> = (f.params.iter())
            .map(|(n, c, t)| (*n, *c, t.ty()))
            .collect();
        let sig = row(self.name, f.type_params, &params, f.ret.ty(), &[]);
        Builtin {
            sig: Some(match self.needs {
                Some((param, bound)) => bounded(sig, param, bound),
                None => sig,
            }),
            effect: f.effect,
            says: Some(Says::Words(f.doc)),
            ..self
        }
    }
    /// Bounds the type parameter `param` of its declaration by `bound`, which no source
    /// can spell.
    fn needs(self, param: &'static str, bound: &'static str) -> Self {
        Builtin {
            needs: Some((param, bound)),
            ..self
        }
    }
    /// Passes a refused operand after the first `n` ([`Typed::stops`]).
    fn stops(mut self, n: usize) -> Self {
        if let Some(t) = &mut self.typed {
            t.stops = n;
        }
        self
    }
    fn fresh(self) -> Self {
        Builtin {
            fresh: true,
            ..self
        }
    }
    fn views(self, at: usize) -> Self {
        Builtin {
            views: Some(at),
            ..self
        }
    }

    fn indexes(self, indexes: Indexes) -> Self {
        Builtin {
            indexes: Some(indexes),
            ..self
        }
    }

    fn changes(self, operand: usize) -> Self {
        Builtin {
            changes: Some(operand),
            ..self
        }
    }
}

/// The rows. Completion offers a shape's methods in this order.
fn table() -> Vec<Builtin> {
    use crate::effects::Effect::{GenOnly, Trap};
    use Capability::{Consume, Modify, Read};
    use Shape::*;
    use Type::{Bool, Int, Unit};
    let str_ = Type::string;
    let t = || Type::Param("T".into());
    let k = || Type::Param("K".into());
    let arr = |e: Type| Type::array(e);
    let opt = |e: Type| Type::option(e);
    let stm = Type::stream;
    let u8_ = || Type::IntN {
        bits: 8,
        signed: false,
    };
    let lists = &[Array, ArrayN, BoundedArray];
    // A method on a number that is one instruction at each type its homes
    // declare it on. Narrower integers have none: they live in an `i32` that
    // `clz` would count from bit 31.
    let unary = |n| b(n).takes(&[1], takes_none);
    // A function of `Simd`, which the checker types from the vector's own type.
    let vector = |n| b(n).spec(Spec::Lanes);
    let mut rows = vec![
        // The pushed value goes into the array. The receiver is `read` because
        // `push` rebuilds the array rather than mutating it (see [`rebuilds`]).
        b("@push").takes(&[2], takes_two).sig(row(
            "@push",
            &["T"],
            &[("self", Read, arr(t())), ("v", Consume, t())],
            arr(t()),
            &[],
        )),
        // The builtin containers' `place at` / `place atSet`. The body names no
        // type, so one pair serves every container and each backend types
        // [`ELEM`] itself; the `Unit` types are inert. `xs[i]` is `@at` too, and
        // the impl method it dispatches to keeps the name `at`.
        b(crate::project::AT)
            .sig(row(
                "@at",
                &[],
                &[("self", Read, Unit), ("i", Read, Int)],
                Unit,
                &["self", "i"],
            ))
            .on(lists)
            .says(Says::Member(Role::Index, 0)),
        b("atSet").sig(row(
            "atSet",
            &[],
            &[("self", Modify, Unit), ("i", Read, Int)],
            Unit,
            &["self", "i"],
        )),
        // `modify`: both write the array back, so the binding must be `mut`.
        b("@pop").takes(&[1], takes_none).sig(row(
            "@pop",
            &["T"],
            &[("self", Modify, arr(t()))],
            opt(t()),
            &[],
        )),
        b("@swapRemove")
            .takes(&[2], |_, _, got| {
                rule!(SwapRemoveArity, got = got.saturating_sub(1))
            })
            .sig(row(
                "@swapRemove",
                &["T"],
                &[("self", Modify, arr(t())), ("i", Read, Int)],
                t(),
                &[],
            ))
            .indexes(Indexes::Element),
        b("@replace")
            .takes(&[3], |n, _, got| takes_two(n, 0, got.saturating_sub(1)))
            .sig(row(
                "@replace",
                &["T"],
                &[
                    ("self", Modify, arr(t())),
                    ("i", Read, Int),
                    ("v", Consume, t()),
                ],
                t(),
                &[],
            ))
            .indexes(Indexes::Element),
        // Rebuilds like `push`: the result carries the possibly reallocated
        // buffer and the statement form writes it back. A named array type
        // (`type Buf = Array<Int64>`) survives through the ordinary coercion.
        b("@reserve").sig(row(
            "@reserve",
            &["T"],
            &[("self", Read, arr(t())), ("n", Read, Int)],
            arr(t()),
            &[],
        )),
        // `clear` releases each element and keeps the buffer for the next fill.
        // `append` moves its argument's elements in, and `copyFrom` overwrites
        // the receiver's with copies of its argument's, reusing the buffer.
        b("@clear").sig(row(
            "@clear",
            &["T"],
            &[("self", Read, arr(t()))],
            arr(t()),
            &[],
        )),
        b("@append").sig(row(
            "@append",
            &["T"],
            &[("self", Read, arr(t())), ("xs", Consume, arr(t()))],
            arr(t()),
            &[],
        )),
        b("@copyFrom").sig(row(
            "@copyFrom",
            &["T"],
            &[("self", Read, arr(t())), ("xs", Read, arr(t()))],
            arr(t()),
            &[],
        )),
        b("@has")
            .on(&[Map])
            .spec(Spec::Finds)
            .says(Says::Member(Role::Contains, 0)),
        // Shrinks the map in place, as `@pop` does an array.
        b("@remove").sig(row(
            "@remove",
            &["K", "V"],
            &[
                ("m", Modify, Type::map(k(), Type::Param("V".into()))),
                ("k", Read, k()),
            ],
            Bool,
            &[],
        )),
        // Copies the keys into a new buffer. `Array<K>`, not `Array<String>`,
        // so an Int64-keyed snapshot does not release its keys as Strings. `K`
        // is the row's own parameter name, which the core's result names too.
        b("@keys").sig(row(
            "@keys",
            &["K", "V"],
            &[("m", Read, Type::map(k(), Type::Param("V".into())))],
            arr(k()),
            &[],
        )),
        // `Show` holds for a type the language renders and a type that declares
        // how it renders (`Checker::type_satisfies`). Both read and keep
        // nothing, so a temporary argument is the caller's to release.
        b("@str")
            .sig(bounded(
                row("@str", &["T"], &[("x", Read, t())], str_(), &[]),
                "T",
                Role::Show.name(),
            ))
            .on(&[Shape::Str, Scalar])
            .spec(Spec::Renders(str_()))
            .fresh()
            .says(Says::Member(Role::Show, 0)),
        b("close").sig(row("close", &["T"], &[("s", Consume, stm(t()))], Unit, &[])),
    ];
    rows.extend([
        // A deep copy of an owned heap value. Completion offers it where the
        // type owns heap by its shape; on a scalar it is the identity.
        b("@copy")
            .takes(&[1], takes_none)
            .on(&[Shape::Str, Array, ArrayN, BoundedArray, Map, Record, Enum])
            .spec(Spec::OwnType)
            .fresh()
            .says(Says::Member(Role::Copy, 0)),
        // Insert-or-add in one probe. The key is read: a miss copies it in.
        b("@tally").sig(row(
            "@tally",
            &["K"],
            &[
                ("m", Read, Type::map(k(), Int)),
                ("k", Read, k()),
                ("n", Read, Int),
            ],
            Type::map(k(), Int),
            &[],
        )),
        // A hit compares the bytes in place; a miss builds the String key once
        // and traps on invalid UTF-8.
        b("@tallyBytes").sig(row(
            "@tallyBytes",
            &[],
            &[
                ("m", Read, Type::map(str_(), Int)),
                ("w", Read, arr(u8_())),
                ("n", Read, Int),
            ],
            Type::map(str_(), Int),
            &[],
        )),
        // Value methods, not `Simd.lane(v, k)`: a value-receiver method name is
        // a global default, and `min`/`max`/`abs` are `std/math` exports, so the
        // rest of the vector surface is on the type name. `anyTrue` and
        // `allTrue` are the wasm instructions' names, which leave `any` and `all`
        // free.
        b("@lane")
            .indexes(Indexes::Lane)
            .takes(&[2], |_, _, got| rule!(LaneArity, got)),
        b("@replaceLane")
            .indexes(Indexes::Lane)
            .takes(&[3], |_, _, got| {
                rule!(ReplaceLaneArity, got = got.saturating_sub(1))
            }),
        b("@anyTrue").takes(&[1], |n, _, got| {
            rule!(MaskArity, what = &n[1..], got = got.saturating_sub(1))
        }),
        b("@allTrue").takes(&[1], |n, _, got| {
            rule!(MaskArity, what = &n[1..], got = got.saturating_sub(1))
        }),
        b("@total").takes(&[1], |_, _, got| {
            rule!(TotalArity, got = got.saturating_sub(1))
        }),
        b("@select").takes(&[3], |_, _, got| {
            rule!(SelectArity, got = got.saturating_sub(1))
        }),
        vector("@simd_of"),
        vector("@simd_load").indexes(Indexes::Lanes),
        vector("@simd_store").indexes(Indexes::Lanes).changes(0),
        vector("@simd_splat"),
        // `min` and `max` follow IEEE-754-2019 `minimum` (wasm's rule): NaN
        // propagates and `-0.0 < +0.0`. Not `minNum` (`llvm.minnum`,
        // `f32::min`). `nearest` rounds ties to even, not away from zero.
        // They sit on the type name so `ceil` stays free for `std/math`.
        vector("@simd_min"),
        vector("@simd_max"),
        vector("@simd_sqrt"),
        vector("@simd_ceil"),
        vector("@simd_floor"),
        vector("@simd_trunc"),
        vector("@simd_nearest"),
        unary("@clz"),
        unary("@ctz"),
        unary("@popcount"),
        unary("@sqrt"),
        // `bytes` copies (`__vyrn_str_bytes_range` allocates), so it does not
        // lend and its result is owned. One row serves both arities: the
        // offsets change nothing about ownership.
        b("bytes")
            .spec(Spec::Builds)
            .takes(&[1, 3], |_, _, got| rule!(BytesArity, got))
            .typed(
                vec![str_(), Int, Int],
                arr(u8_()),
                Some(|_, i, _, t| match i {
                    0 => rule!(BytesType, t),
                    _ => rule!(BytesOffsets, n = t),
                }),
            )
            .stops(1)
            .views(0)
            .indexes(Indexes::Bytes),
        // The stamped form: the site is a literal the loader wrote, which no
        // user can spell because `@panicAt` does not lex. A desugar writes it
        // with the message alone, for the loader to stamp.
        b(crate::ast::PANIC_AT)
            .spec(Spec::Traps(None))
            .effect(Trap)
            .takes(&[1, 2], panic_arity)
            .typed(vec![str_(), str_()], Type::Never, Some(panic_type)),
        b("blackBox").takes(&[1], takes_one).spec(Spec::Barrier),
        b("@pull").spec(Spec::Pulls),
        b("@strAppend").spec(Spec::Joins),
        // The copy of a value that holds a type with an `impl Copy`, which the core
        // writes for `@copy`. It states no clause, because that `impl` answers what it
        // likes.
        b("@copyParts")
            .takes(&[1], takes_none)
            .spec(Spec::OwnType)
            .fresh(),
        // `@copyFrom` as `@copyParts` is `@copy`.
        b("@copyFromParts").spec(Spec::Rebuilds).sig(row(
            "@copyFromParts",
            &["T"],
            &[("self", Read, arr(t())), ("xs", Read, arr(t()))],
            arr(t()),
            &[],
        )),
        // String `a + b` keys its operands' releases at this row, and an
        // interpolation each of its pieces at `a`.
        b("@concat").fresh().spec(Spec::Joins).sig(row(
            "@concat",
            &[],
            &[("a", Read, str_()), ("b", Read, str_())],
            str_(),
            &[],
        )),
        b("toJson").takes(&[1], |_, _, got| rule!(ToJsonArity, got)),
        // Both fold to literals, whose release is a no-op (`cap == 0`).
        b("jsonSchema"),
        b("schemaOf"),
        b("fromJson").needs("T", DECODABLE),
        b("validate").needs("T", DECODABLE),
        b("checkRules").needs("T", DECODABLE),
        b("rulesOf").needs("T", DECODABLE),
        // An input path as the project root spells it, so an output keyed by
        // a path does not depend on the importer's spelling.
        b("appPath").gen_route("runtime$appPathGenV"),
        b("moduleInterface").spec(Spec::Routes(crate::checker::GEN_ENTRY_MODULE_INTERFACE)),
        b("moduleCode").spec(Spec::Routes(crate::checker::GEN_ENTRY_MODULE_CODE)),
        // The argument is a contract name, not a value: inert. The checker
        // refuses anything but a declared contract name.
        b("contractOf"),
        b("lex")
            .spec(Spec::Routes(crate::checker::GEN_ENTRY_LEX))
            .takes(&[1], takes_one)
            .typed_as_declared(None),
        b("vyrnModule")
            .spec(Spec::Routes(crate::checker::GEN_ENTRY_VYRN_MODULE))
            .takes(&[1], takes_one)
            .typed_as_declared(None),
        b("vyrnType")
            .spec(Spec::Routes(crate::checker::GEN_ENTRY_VYRN_TYPE))
            .takes(&[1], takes_one)
            .typed_as_declared(None),
        b("testImports")
            .spec(Spec::Routes(crate::checker::GEN_ENTRY_TEST_IMPORTS))
            .takes(&[1], takes_one)
            .typed_as_declared(None),
        b("codeRuns")
            .spec(Spec::Routes(crate::checker::GEN_ENTRY_CODE_RUNS))
            .takes(&[1], takes_one)
            .typed_as_declared(None),
        b("valueChains")
            .spec(Spec::Routes(crate::checker::GEN_ENTRY_VALUE_CHAINS))
            .takes(&[1], takes_one)
            .typed_as_declared(None),
        // The parser a grammar writes, or the report of why it writes none.
        b("syntaxParser")
            .spec(Spec::Host)
            .takes(&[1], takes_one)
            .typed_as_declared(None),
        // The reports of a grammar's refusals, as a module over its parser.
        b("syntaxReporter")
            .spec(Spec::Host)
            .takes(&[1], takes_one)
            .typed_as_declared(None),
        b("render")
            .spec(Spec::Host)
            .takes(&[1], takes_one)
            .typed_as_declared(Some(|_, _, _, t| rule!(RenderType, t)))
            .stops(0),
        b("name")
            .spec(Spec::Host)
            .takes(&[1], takes_one)
            .typed_as_declared(None),
        b("diag")
            .spec(Spec::Host)
            .takes(&[3], |n, want, got| rule!(GenArity, name = n, want, got))
            .typed_as_declared(None),
        // Input copied as code, checked against the bytes the host read.
        b("codeAt")
            .spec(Spec::Host)
            .takes(&[4], |n, want, got| rule!(GenArity, name = n, want, got))
            .typed_as_declared(None),
        // Where errors in a `Code` show; never its author.
        b("at")
            .spec(Spec::Host)
            .takes(&[4], |n, want, got| rule!(GenArity, name = n, want, got))
            .typed_as_declared(None),
        b(crate::ast::QUOTE).spec(Spec::Host).effect(GenOnly),
        b(crate::checker::GEN_REFLECT).spec(Spec::Host),
        b(crate::checker::GEN_NEXT_INT).spec(Spec::Host),
        b(crate::checker::GEN_NEXT_STR).spec(Spec::Host),
        b(crate::checker::GEN_CODE).spec(Spec::Host),
        b(crate::checker::GEN_RESULT).spec(Spec::Host),
        // A tag's hole: the core writes the case of `Value` that holds it, and
        // its text where none does (`core::Builder::hole`).
        b(crate::ast::TAG_VALUE)
            .sig(bounded(
                row(
                    crate::ast::TAG_VALUE,
                    &["T"],
                    &[("x", Read, t())],
                    Type::Named("Value".into()),
                    &[],
                ),
                "T",
                Role::Show.name(),
            ))
            .spec(Spec::Renders(Type::Named("Value".into()))),
    ]);
    rows = rows.into_iter().map(Builtin::declared).collect();
    // A row's spec has one home: its builder or its first declaration in METHODS.
    for (i, row) in rows.iter_mut().enumerate() {
        if let Some(m) = METHODS.iter().find(|m| m.row == i) {
            assert!(row.spec.is_none(), "{} states its spec twice", row.name);
            row.spec = Some((m.spec)());
        }
    }
    rows
}

/// The `intrinsic fn` declarations of the std modules that declare one, parsed
/// once from the copies the compiler embeds. Only a program no link bound
/// reads them ([`Program::intrinsics`]); a linked program reads the ones its
/// imports bound.
pub fn intrinsics() -> &'static [Function] {
    static INTRINSICS: OnceLock<Vec<Function>> = OnceLock::new();
    INTRINSICS.get_or_init(|| {
        let sources = [
            include_str!("../../../std/io.vyrn"),
            include_str!("../../../std/assert.vyrn"),
            include_str!("../../../std/stream.vyrn"),
            include_str!("../../../std/strings.vyrn"),
            include_str!("../../../std/sorting.vyrn"),
        ];
        (sources.iter())
            .flat_map(|src| {
                let tokens = crate::lexer::lex(src).expect("a std module lexes");
                crate::parser::parse_accum(tokens).0.functions
            })
            .filter(|f| f.is_intrinsic)
            .collect()
    })
}

/// Whether `f` is an `intrinsic fn` of an `impl T { .. }`: a builtin's
/// declaration, which states what its row's calls assume ([`resizes`]). No
/// link binds it, so no program calls it by name.
pub fn declares_method(f: &Function) -> bool {
    f.is_intrinsic && crate::ast::owner_of(&f.name).is_some()
}

/// The text of each std home that declares a builtin's method, which
/// `build.rs` read, by path.
static METHOD_SOURCES: &[&str] = include!(concat!(env!("OUT_DIR"), "/method_sources.rs"));

/// The declarations of builtins' methods ([`declares_method`]), in their
/// homes' order, then the members std/types/array-protocols gives them. Parsed on
/// the first call: `vyrn why --postulates`, the tests, and a checker or
/// judgment that reads a clause calling a method ([`method_decl`]) ask.
pub fn methods() -> impl Iterator<Item = &'static Function> {
    home_methods().chain(given_methods())
}

/// The methods the homes declare.
fn home_methods() -> impl Iterator<Item = &'static Function> {
    homes_with("")
}

/// The methods of the homes whose text holds `text`, each home parsed once,
/// on the first ask for it.
fn homes_with(text: &str) -> impl Iterator<Item = &'static Function> + '_ {
    static HOMES: OnceLock<Vec<OnceLock<Vec<Function>>>> = OnceLock::new();
    let homes = HOMES.get_or_init(|| METHOD_SOURCES.iter().map(|_| OnceLock::new()).collect());
    let homes = METHOD_SOURCES.iter().zip(homes);
    homes
        .filter(move |(src, _)| src.contains(text))
        .flat_map(|(src, home)| {
            home.get_or_init(|| {
                let tokens = crate::lexer::lex(src).expect("a std home lexes");
                let parsed = crate::parser::parse_accum(tokens).0.functions;
                parsed.into_iter().filter(declares_method).collect()
            })
        })
}

/// [`built_in_methods`], built once, apart from [`home_methods`] so a
/// clause read of a home's method parses no protocol.
fn given_methods() -> &'static [Function] {
    static GIVEN: OnceLock<Vec<Function>> = OnceLock::new();
    GIVEN.get_or_init(|| built_in_methods().collect())
}

/// [`built_in_methods`] of the types whose home declares `intrinsic_types`
/// (`Array.push` in std/arrays): a home's API and laws list them with its own.
pub fn home_built_in_methods(
    intrinsic_types: &[crate::ast::IntrinsicType],
) -> impl Iterator<Item = Function> + '_ {
    built_in_methods().filter(move |f| {
        let home = (f.params.first()).and_then(|p| crate::types::home_key(&p.ty));
        home.is_some_and(|h| intrinsic_types.iter().any(|t| t.name == h))
    })
}

/// The members of std/types/array-protocols' impls (`Resizable` and `Store`), each as
/// its owner's method (`BoundedArray.push`) with its protocol member's clause
/// and, where it writes none, its doc.
fn built_in_methods() -> impl Iterator<Item = Function> {
    let ArrayProtocols { impls, protocols } = array_protocols();
    impls.iter().flat_map(move |imp| {
        let decl = protocols.iter().find(|p| p.name == imp.protocol);
        let key = crate::types::owner_key(&imp.ty);
        let members = decl.zip(key).into_iter().flat_map(move |(decl, key)| {
            imp.methods.iter().filter_map(move |f| {
                let sig = decl.methods.iter().find(|m| m.name == f.name)?;
                let clause = (sig.clause.clone()).map(|c| crate::loader::member_clause(sig, c, f));
                // The member's own parameters first, as a home's `impl<T>` binds them.
                let mut type_params = f.type_params.clone();
                type_params.rotate_left(imp.type_params.len());
                Some(Function {
                    name: crate::ast::owned_name(&key, &f.name).into(),
                    type_params,
                    doc: f.doc.clone().or_else(|| sig.doc.clone()),
                    ret_clause: clause,
                    ..f.clone()
                })
            })
        });
        members
    })
}

/// The declaration in its home of the builtin method whose calls are the row
/// `internal` (`@remove` is `Map.remove`), or of a role's row the member of
/// the one impl of the role std/types/builtins declares (`@has` is `Contains.has`
/// on `Map`): the callee a checker and a judgment read, as they read a
/// declared function. `None` for a row no home declares, or that two homes
/// or two impls declare.
pub fn method_decl(internal: &str) -> Option<&'static Function> {
    let mut rows = METHODS.iter().filter(|m| m.internal() == internal);
    match (rows.next(), rows.next()) {
        (Some(m), None) => {
            let name = crate::ast::owned_name(m.owner, m.name);
            let text = format!("intrinsic fn {}", m.name);
            let home = homes_with(&text).find(|f| f.name == name);
            home.or_else(|| given_methods().iter().find(|f| f.name == name))
        }
        (None, _) => {
            let role = row_role(internal)?;
            let mut impls = BUILT_IN.iter().filter(|(p, _)| *p == role.name());
            let (Some((_, key)), None) = (impls.next(), impls.next()) else {
                return None;
            };
            built_in_member(role.name(), key, role.member(0))
        }
        _ => None,
    }
}

/// The module that declares the built-in types' impls.
pub const BUILT_IN_HOME: &str = "std/types/builtins";

/// The copy of std/types/builtins the compiler embeds.
const BUILT_IN_SRC: &str = include_str!("../../../std/types/builtins.vyrn");

/// The impls of std/types/builtins, parsed once from [`BUILT_IN_SRC`]. Only
/// `vyrn why --postulates` and a judgment's census ask; a reader of one
/// protocol's impls parses those alone ([`built_in_impls_of`]).
pub fn built_in_impls() -> &'static [crate::ast::ImplBlock] {
    static IMPLS: OnceLock<crate::types::Impls> = OnceLock::new();
    IMPLS.get_or_init(|| parse_impls(BUILT_IN_SRC))
}

fn parse_impls(src: &str) -> crate::types::Impls {
    let tokens = crate::lexer::lex(src).expect("the built-in impls lex");
    crate::parser::parse_accum(tokens).0.impls
}

/// The impls of `protocol` in std/types/builtins, parsed on the first ask for that
/// protocol from their blocks' text alone: `Key<m: Contains>` in a module
/// every program loads reads `Contains`'s one impl (its predicate's `m.has`
/// and the kind's associated `Key`), and parsing all of std/types/builtins for it
/// cost each check about 2,200 allocations. A block runs
/// from a line that starts `impl` to its `}`: the line's own end, or a line
/// that is `}` alone.
pub fn built_in_impls_of(protocol: &str) -> &'static [crate::ast::ImplBlock] {
    static OF: std::sync::Mutex<Vec<(String, &'static [crate::ast::ImplBlock])>> =
        std::sync::Mutex::new(Vec::new());
    let mut of = OF.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((_, impls)) = of.iter().find(|(p, _)| p == protocol) {
        return impls;
    }
    let head = format!(" {protocol} for ");
    let mut text = String::new();
    let mut inside = false;
    for line in BUILT_IN_SRC.lines() {
        if line.starts_with("impl") {
            inside = line.contains(&head);
            if inside && line.trim_end().ends_with('}') {
                text.extend([line, "\n"]);
                inside = false;
                continue;
            }
        }
        if inside {
            text.extend([line, "\n"]);
            inside = line != "}";
        }
    }
    let impls: &'static [crate::ast::ImplBlock] =
        Vec::leak(parse_impls(&text).into_iter().collect());
    of.push((protocol.to_string(), impls));
    impls
}

/// std/types/array-protocols: the protocols the arrays' clause-carrying methods
/// implement and their built-in impls, which no module imports. Apart from
/// std/types/builtins, so a compile that reads a role's member parses none of it.
struct ArrayProtocols {
    impls: Vec<crate::ast::ImplBlock>,
    protocols: Vec<crate::ast::ProtocolDecl>,
}

/// std/types/array-protocols, parsed once from the copy the compiler embeds.
fn array_protocols() -> &'static ArrayProtocols {
    static PARSED: OnceLock<ArrayProtocols> = OnceLock::new();
    PARSED.get_or_init(|| {
        let src = include_str!("../../../std/types/array-protocols.vyrn");
        let tokens = crate::lexer::lex(src).expect("the array protocols lex");
        let program = crate::parser::parse_accum(tokens).0;
        ArrayProtocols {
            impls: program.impls.into_iter().collect(),
            protocols: program.protocols,
        }
    })
}

/// The member `member` of the impl of `protocol` that std/types/builtins declares
/// for the built-in type whose key is `key`.
pub fn built_in_member(protocol: &str, key: &str, member: &str) -> Option<&'static Function> {
    built_in_member_of(protocol, key, member).map(|(_, f)| f)
}

/// [`built_in_member`] with the impl that declares it, whose type
/// parameters a receiver's type arguments bind ([`crate::types::under_head`]).
pub fn built_in_member_of(
    protocol: &str,
    key: &str,
    member: &str,
) -> Option<(&'static crate::ast::ImplBlock, &'static Function)> {
    let imp = (built_in_impls_of(protocol).iter())
        .find(|i| i.protocol == protocol && crate::types::serves(&i.ty, key))?;
    let f = (imp.methods.iter().chain(&imp.places)).find(|f| f.name == member)?;
    Some((imp, f))
}

/// The protocol whose built-in impl for the type keyed `key` declares the
/// projection `member`, and that projection: `nth` of `Array`'s `Iterate`.
pub fn built_in_place(
    key: &str,
    member: &str,
) -> Option<(
    &'static str,
    &'static crate::ast::ImplBlock,
    &'static Function,
)> {
    let places = |p: &str| {
        (PROTOCOLS.iter()).any(|q| {
            q.name == p && (q.members.iter()).any(|m| m.name == member && m.result_cap.is_some())
        })
    };
    (BUILT_IN.iter().filter(|&&(p, k)| k == key && places(p))).find_map(|&(p, _)| {
        let (imp, f) = built_in_member_of(p, key, member)?;
        Some((p, imp, f))
    })
}

/// Whether some prelude protocol declares the projection `member`, which a
/// built-in impl may give a type: `nth`, `at`.
pub fn projects(member: &str) -> bool {
    projecting(member).is_some()
}

/// The prelude protocol that declares the projection `member`.
pub fn projecting(member: &str) -> Option<&'static str> {
    let declares = |m: &Member| m.name == member && m.result_cap.is_some();
    (PROTOCOLS.iter().find(|p| p.members.iter().any(declares))).map(|p| p.name)
}

/// A case of a builtin method's clause, as the prover reads it: the bounds
/// it states on the receiver's length where the call starts, which a length
/// outside them refutes, and those on the shift of the length the call hands
/// back, the result's or else the receiver's (`hi` is `None` where unbounded).
pub type Resize = ((Option<i64>, Option<i64>), (i64, Option<i64>));

/// The cases of the clause the declaration of the builtin `internal`'s method
/// in its home states ([`methods`]), over the call's shape (`xs.push(v)`
/// is `xs = @push(xs, v)`), for a call with `args`. No body proves it: it is
/// a postulate. The table is written from the declarations, because parsing
/// them would cost every compile with a push. A call at another arity than
/// the declaration's (`bytes(s, from, to)`) states nothing, and so does a
/// row that builds its result from a name (`bytes(s)`): read from a name,
/// `bytes` proved 9 more static rows, run 342 times in all, for 1.6% more
/// `elide: summaries` allocations on the site export; from a String literal
/// (`bytes("..")`) it costs none.
pub fn resizes(
    internal: &str,
    args: &[(crate::core::Arg, Capability)],
) -> Option<&'static [Resize]> {
    use crate::core::{Arg, Val};
    let row = builtin(internal)?;
    let named = matches!(
        args.first(),
        Some((Arg::Val(Val::Name(_)) | Arg::Place(_), _))
    );
    let arity = row
        .sig
        .as_ref()
        .is_some_and(|f| f.params.len() != args.len());
    if arity || (named && matches!(row.spec, Some(Spec::Builds))) {
        return None;
    }
    let mut rows = resizes::RESIZES.iter();
    let cases = rows.find(|(n, ..)| *n == internal).map(|(_, c, _)| *c);
    cases.filter(|c| !c.is_empty())
}

/// What the clause of the builtin `internal`'s method in its home, or of
/// its prelude protocol member (`Copy`'s `copy`), states about its result
/// ([`crate::core::check::flows`]), written into the table [`resizes`]
/// reads, for the same reason. Empty for any other name.
pub fn flows(internal: &str) -> &'static [Flow] {
    let mut rows = resizes::RESIZES.iter();
    rows.find(|(n, ..)| *n == internal)
        .map_or(&[], |(.., f)| *f)
}

/// The operand that the builtin `internal`, called with its `n` operands, answers a copy
/// of at another type ([`Builtin::views`]). More operands than its first name a part.
pub fn views(internal: &str, n: usize) -> Option<usize> {
    builtin(internal)?.views.filter(|_| n == 1)
}

/// The parameter whose items, in the order a walk meets them, the builtin
/// `internal` answers a copy of, as its clause states ([`Flow::Items`]). The
/// facts of such a clause are judged where it is called, so no flow is listed.
pub fn items(internal: &str) -> Option<usize> {
    let mut rows = resizes::ITEMS.iter();
    rows.find(|(n, ..)| *n == internal).map(|(_, k, _)| *k)
}

/// The protocols the clauses of [`items`] stand under. They are in the table because
/// reading them from the declarations costs a parse, which each check would pay.
pub fn item_bounds() -> impl Iterator<Item = &'static str> {
    resizes::ITEMS.iter().flat_map(|(.., bs)| *bs).copied()
}

/// The machine operation of one `intrinsic fn`: the row of the emitter's one
/// table of them ([`intrinsic_ops`]).
pub struct IntrinsicOp {
    /// The declaration's linked name: `std/task` and `std/files` link theirs as
    /// `task$name` and `fs$name`.
    pub name: &'static str,
    /// What the call emits; [`Spec::Routes`] names the `std/runtime` function
    /// a run calls, and [`Spec::Traps`] may name one.
    pub spec: Spec,
    /// The function a generator host calls instead, which reads through the
    /// loader's resolver; `None` where the run's route serves both.
    pub gen_route: Option<&'static str>,
    /// The check a call owes on its operands ([`indexes`]).
    pub indexes: Option<Indexes>,
}

/// The check a call of the builtin or intrinsic `name` owes on its operands.
pub fn indexes(name: &str) -> Option<Indexes> {
    match builtin(name) {
        Some(b) => b.indexes,
        None => intrinsic_op(name)?.indexes,
    }
}

impl IntrinsicOp {
    /// The route a call takes on a host: the generator's where one is
    /// written, else the run's. `None` for an operation that is no route.
    pub fn route(&self, gen_host: bool) -> Option<&'static str> {
        let run = match self.spec {
            Spec::Routes(r) | Spec::Traps(Some(r)) => Some(r),
            _ => None,
        };
        self.gen_route.filter(|_| gen_host).or(run)
    }
}

/// The operations whose result is a position in the first argument, which holds until that
/// argument changes: `std/map`'s `find` and `insert`. The ownership judgment reads such a
/// result as a borrow.
pub const POSITIONS: [&str; 2] = ["find", "insert"];

/// The machine operation of each `intrinsic fn`, by its linked name: the
/// emitter's one table of them (`vyrn_lower::core::builtin_rows`). The std
/// declaration is the call's signature, doc and effects; the row is what the
/// call emits.
pub fn intrinsic_ops() -> &'static [IntrinsicOp] {
    static OPS: OnceLock<Vec<IntrinsicOp>> = OnceLock::new();
    OPS.get_or_init(|| {
        use Type::{Float, Float32, Unit};
        let uint = |bits| Type::IntN {
            bits,
            signed: false,
        };
        let op = |name, spec| IntrinsicOp {
            name,
            spec,
            gen_route: None,
            indexes: None,
        };
        let routed = |name, run, gen_route| IntrinsicOp {
            name,
            spec: Spec::Routes(run),
            gen_route,
            indexes: None,
        };
        let bytes = Type::array(uint(8));
        let waits = HOST_OPS.map(|name| op(name, Spec::HostWait(bytes.clone())));
        let mut rows = vec![
            op("print", Spec::Renders(Unit)),
            op("numberAt", Spec::Loads),
            op("num$float32Bits", Spec::Bits(Float32, uint(32))),
            op("num$float32FromBits", Spec::Bits(uint(32), Float32)),
            op("num$float64Bits", Spec::Bits(Float, uint(64))),
            op("num$float64FromBits", Spec::Bits(uint(64), Float)),
            op("text$stringFromBytes", Spec::Builds),
            // A copy with no UTF-8 check: a cut at two character boundaries is valid.
            IntrinsicOp {
                indexes: Some(Indexes::Bytes),
                ..op("stringOf", Spec::Builds)
            },
            // A producer builds the stream's six-word header. `close` frees what the
            // producer was handed, the array's buffer or the step's capture block. The
            // runtime dispatches a pull by the step's signature.
            op("fromArray", Spec::Builds),
            op("fromStep", Spec::Builds),
            op("boxStream", Spec::Effect(Type::Int)),
            op("unboxStream", Spec::Builds),
            op("pullAt", Spec::Builds),
            // `std/arrays/fixed`'s `concat`: the elements of both operands, moved
            // bitwise into the result's slot. Neither operand is released.
            op("concat", Spec::Builds),
            // Its `bounded`: the elements of an inline array, moved the same way.
            op("bounded", Spec::Builds),
            // Its `heaped`: the elements of a `BoundedArray`, moved into a block.
            op("heaped", Spec::Builds),
            // Its `filled`: an inline array of copies of one value.
            op("filled", Spec::Builds),
            op("panic", Spec::Traps(None)),
            op("exit", Spec::Traps(Some("runtime$exitV"))),
            op("task$hostSleep", Spec::HostWait(Unit)),
            op("task$hostCancel", Spec::Effect(Unit)),
            op("task$hostDone", Spec::Effect(Unit)),
            op("task$taskId", Spec::Tasks),
            op("task$taskTake", Spec::Tasks),
            op("task$taskFree", Spec::Tasks),
            op("task$taskLeave", Spec::Tasks),
            op("task$taskWait", Spec::HostWait(Unit)),
            op("task$hostResume", Spec::Resumes),
            op("task$hostStop", Spec::Resumes),
            op("blockFor", Spec::Blocks),
            op("blockPut", Spec::Blocks),
            op("blockMoved", Spec::Blocks),
            op("runTurns", Spec::Blocks),
            op("places$moveInto", Spec::Blocks),
            op("translated", Spec::Translated),
            op("translates", Spec::Translates),
            op(
                "values$anyValue",
                Spec::Written(crate::loader::VALUE_MAKERS),
            ),
            op("runLanes", Spec::Kernels),
            op("laneTurns", Spec::DeviceTurns),
            op("claim", Spec::Claims),
            op("find", Spec::Finds),
            op("insert", Spec::Removes),
            op("arraySend", Spec::Away(Away::Send)),
            op("askDevice", Spec::Away(Away::Ask)),
            op("arrayHome", Spec::Away(Away::Home)),
            op("arrayHeld", Spec::Away(Away::Home)),
            op("arrayElement", Spec::Away(Away::Element)),
            op("arrayCount", Spec::Away(Away::Count)),
            op("arrayForget", Spec::Away(Away::Forget)),
            op("arrayAsk", Spec::Away(Away::About)),
            routed(
                "fs$textAt",
                "runtime$readFileV",
                Some("runtime$readFileGenV"),
            ),
            routed(
                "fs$bytesAt",
                "runtime$readFileBytesV",
                Some("runtime$readFileBytesGenV"),
            ),
            // The built-in `Hashable` impls (`std/types/builtins`): a call of
            // `hash` by name runs the body a map's lane mixes the key with.
            routed("Hashable$IntN$hash", "runtime$hashInt64V", None),
            routed("Hashable$UIntN$hash", "runtime$hashInt64V", None),
            routed("Hashable$Bool$hash", "runtime$hashBoolV", None),
            routed("Hashable$String$hash", "runtime$hashStringV", None),
            routed("env$env", "runtime$envV", None),
            routed("crypto$randomBytes", "runtime$randomBytesV", None),
            routed("env$args", "runtime$argsV", None),
            routed("readLine", "runtime$readLineV", None),
            routed("writeStdout", "runtime$writeStdoutV", None),
            routed("printError", "runtime$printErrorV", None),
            routed("fs$writeBytes", "runtime$writeFileBytesV", None),
            routed("fs$copyAt", "runtime$copyFileV", None),
            routed("fs$makeDir", "runtime$makeDirV", None),
            routed("fs$removeDirAt", "runtime$removeDirV", None),
            routed("fs$removeFileAt", "runtime$removeFileV", None),
            routed("fs$statFile", "runtime$statFileV", None),
            routed("fs$renameAt", "runtime$renameFileV", None),
            routed("fs$fsyncAt", "runtime$fsyncFileV", None),
            routed(
                "fs$namesAt",
                "runtime$listDirV",
                Some("runtime$listDirGenV"),
            ),
        ];
        rows.extend(waits);
        rows
    })
}

/// The host's operations: each intrinsic passes packed fields (`std/runtime/host-fields`), waits, and
/// answers packed fields. `hostX` is the import `vyrn_wait.x` ([`host_op_import`]), and each
/// host has code for `x`.
pub const HOST_OPS: [&str; 5] = [
    "hostFetch",
    "hostSocket",
    "hostProcess",
    "hostTls",
    "hostForeign",
];

/// The field of the import module `vyrn_wait` that the host operation `name` calls.
pub fn host_op_import(name: &str) -> String {
    (name
        .strip_prefix("host")
        .expect("a host operation is `hostX`"))
    .to_ascii_lowercase()
}

/// The row of [`intrinsic_ops`] for the intrinsic `name`, by its linked name.
pub fn intrinsic_op(name: &str) -> Option<&'static IntrinsicOp> {
    intrinsic_ops().iter().find(|o| o.name == name)
}

/// Every builtin, in [`table`]'s order.
pub fn builtins() -> &'static [Builtin] {
    static ROWS: OnceLock<Vec<Builtin>> = OnceLock::new();
    ROWS.get_or_init(table)
}

/// Whether `name` is a built-in or one of the program's `intrinsics`, called by that name,
/// `name(x)`: a method's row has an internal spelling (`@push`), which no member shares.
pub fn plain_row(name: &str, intrinsics: &[Function]) -> bool {
    !name.starts_with('@') && (builtin(name).is_some() || intrinsics.iter().any(|f| f.name == name))
}

/// The row a call site's name keys, in constant time: every call expression
/// asks.
pub fn builtin(name: &str) -> Option<&'static Builtin> {
    row_of(name).map(|i| &builtins()[i])
}

/// The index in [`builtins`] of the row `name` keys, in constant time.
pub fn row_of(name: &str) -> Option<usize> {
    static BY_NAME: OnceLock<crate::hash::QuickMap<&'static str, usize>> = OnceLock::new();
    let at = BY_NAME.get_or_init(|| {
        builtins()
            .iter()
            .enumerate()
            .map(|(i, b)| (b.name, i))
            .collect()
    });
    at.get(name).copied()
}

/// Whether `name` shrinks its receiver in place and hands back what it took.
pub fn removes(name: &str) -> bool {
    builtin(name).is_some_and(|b| b.spec == Some(Spec::Removes))
}

/// A builtin's method as the home of its receiver's type declares it, an
/// `intrinsic fn` of `impl T { .. }`: a row of the table [`METHODS`], which a
/// test writes from the declarations, because parsing them would cost every
/// compile.
pub struct Method {
    /// The receiver's type, as [`owner_key`] names it.
    pub owner: &'static str,
    /// The spelling `recv.name(..)` writes.
    pub name: &'static str,
    /// The row a call becomes, by its index in [`builtins`].
    pub row: usize,
    /// The declaration's signature, which the editor shows as code.
    pub detail: &'static str,
    /// The first paragraph of its doc, which the editor shows under it.
    pub doc: &'static str,
    /// What the row's calls do, as the declaration states it.
    pub spec: fn() -> Spec,
}

pub use methods::METHODS;

impl Method {
    /// The name of the row a call becomes.
    pub fn internal(&self) -> &'static str {
        builtins()[self.row].name
    }
}

/// The key of the receiver type `ty` in [`METHODS`]: its home's type key, or
/// for an `Array<T, N>` or a `BoundedArray`, which share the home of `Array`,
/// the key of its own `impl` block.
pub fn owner_key(ty: &Type) -> Option<&'static str> {
    match ty {
        Type::App(Head::Intrinsic(k @ (Intrinsic::ArrayN | Intrinsic::BoundedArray)), _) => {
            Some(k.key())
        }
        t => crate::types::built_in_key(t),
    }
}

/// Returns the internal name `recv.name(..)` defaults to, if any.
pub fn method_builtin(name: &str) -> Option<&'static str> {
    let declared = METHODS
        .iter()
        .find(|m| m.name == name)
        .map(Method::internal);
    let member = ROLE_ROWS.iter().find(|(role, _)| role.member(0) == name);
    declared.or_else(|| member.map(|(_, row)| *row))
}

/// Returns the surface spelling of an internal method-builtin name (`@push` to
/// `push`, `@copy` to `copy`) for a diagnostic; any other name is returned
/// unchanged.
pub fn method_surface(internal: &str) -> &str {
    surface_of(internal).unwrap_or(internal)
}

/// The surface spelling of the method-form builtin named `internal`, or `None`
/// for any other name.
pub fn surface_of(internal: &str) -> Option<&'static str> {
    let declared = METHODS
        .iter()
        .find(|m| m.internal() == internal)
        .map(|m| m.name);
    declared.or_else(|| row_role(internal).map(|role| role.member(0)))
}

/// The row that answers `x::protocol.name(..)` for a type with no impl of its own.
pub fn named_row(protocol: &str, name: &str) -> Option<&'static str> {
    let is = |role: Role| role.name() == protocol && role.member(0) == name;
    (ROLE_ROWS.iter().find(|&&(role, _)| is(role))).map(|&(_, row)| row)
}

/// The row the role member whose linked name is `f` answers: the impl
/// member `Contains$Bag$has` answers `@has`.
pub fn member_row(f: &str) -> Option<&'static str> {
    let member = |role: Role| crate::types::impl_method_key(f, role.name(), role.member(0));
    (ROLE_ROWS.iter().find(|&&(role, _)| member(role).is_some())).map(|&(_, row)| row)
}

/// The role whose member the row `internal` answers for a type with no impl
/// of its own: `@copy` answers `Copy`'s.
pub fn row_role(internal: &str) -> Option<Role> {
    (ROLE_ROWS.iter().find(|(_, row)| *row == internal)).map(|&(role, _)| role)
}

/// The row that answers a prelude protocol's member for a type with no impl
/// of its own: `x.toString()` on a number renders it, `x.copy()` on a record
/// copies it structurally and `xs.at(i)` on an array reads the element. The
/// parser writes the member's call as the row's unless the module answers to
/// the spelling.
const ROLE_ROWS: [(Role, &str); 4] = [
    (Role::Show, "@str"),
    (Role::Copy, "@copy"),
    (Role::Index, crate::project::AT),
    (Role::Contains, "@has"),
];

/// Every builtin's contract, in the table's order.
pub fn all<'a>() -> impl Iterator<Item = &'a Function> {
    builtins().iter().filter_map(|b| b.sig.as_ref())
}

/// What `std/gpu/kernels` asks of an array a device holds, whose elements may be there alone. In a
/// kernel each array is on the device, so [`Away::Home`] holds and [`Away::Count`] is the length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Away {
    /// The array itself, which the device also holds from here on.
    Send,
    /// Copies the elements back if they are away, and answers whether they are here.
    Home,
    /// How many elements there are, here or away.
    Count,
    /// One element of an array whose elements are away, which the host has brought into its place.
    Element,
    /// Ends the device's hold.
    Forget,
    /// A table of words about the array, which each device's host reads and may change until one
    /// answers.
    About,
    /// The array itself, a table of words the library's host has read and may have changed. It
    /// names no array a device holds.
    Ask,
}

/// What a builtin's specification row states about its operands and its
/// result. A builtin with such a row is a `call`, not a gap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Spec {
    /// The bits of an operand of the first type, read as the second, which has its size.
    Bits(Type, Type),
    /// One operand, at whatever type the row put on the name it reads, and a
    /// result of that same type.
    OwnType,
    /// One operand at one of these types, and a result at the operand's type.
    /// The checker refuses any other type; the operand's width picks the one
    /// instruction (`x.clz()` of a `UInt32` is `i32.clz`).
    Unary(Vec<Type>),
    /// One operand at its own type, handed back as the same value, not a
    /// copy, behind an optimization barrier (`blackBox`).
    Barrier,
    /// One operand at the type the row put on its name, and a result at the
    /// stated type (`print`, `@str`). The checker types the operand over a
    /// union; the emitter picks the rendering by the operand's type.
    Renders(Type),
    /// A message at `String`, and for `@panicAt` the site as a string
    /// literal; or the operands of the `std/runtime` function it names. The
    /// call never returns; the `St::Trap` after it ends the path.
    Traps(Option<&'static str>),
    /// A receiver first, rebuilt in place by the runtime; the store after the
    /// call puts the result back into the name.
    ///
    /// An array receiver takes at most one operand at its name's type; the
    /// result is the receiver's own storage. `@tally` takes a map, a key at
    /// its key type and an `Int64` count; it reads the key and never takes it (a miss stores a copy), so
    /// the caller releases its key on both paths. `@tallyBytes` reads bytes
    /// instead, and a miss stores a String built from them.
    Rebuilds,
    /// A SIMD operation. The vector operand's type chooses the
    /// instruction; a lane index is a literal the checker proved in range.
    Lanes,
    /// A host import a compiled generator calls:
    /// A quote and the `Code` builtins answer a `Code` handle,
    /// `render` answers a String, and `__vyrnGen*` move a value out of the
    /// host as atoms. A quote's hole tag is its operand's type. Only a
    /// generator reaches one.
    Host,
    /// A call to the named function, which the program links: an entry a
    /// generator host synthesizes, or a `std` function a builtin routes to
    /// ([`Builtin::route`]). The emitter reads it as a declared callee.
    Routes(&'static str),
    /// A receiver the call changes in its own storage. `@pop` takes an array
    /// and hands back an `Option` of the last element, `@swapRemove` an
    /// array and an index at `Int64` and hands back the element there.
    /// `@replace` takes an array, an index at `Int64` and an element, stores
    /// the element there and hands back the one it displaced.
    /// `@remove` takes a map and a key at the map's key type, releases the
    /// key and value the entry held, and answers whether it held one.
    Removes,
    /// A map and a key at the map's key type. The answer is a `Bool`: whether
    /// the map holds an entry for the key.
    Finds,
    /// Operands at their names' types, and a result the call builds in its
    /// own storage, at the type its declaration states.
    Builds,
    /// One operand at its name's type, and a result at the stated type. The
    /// call releases it (`close`), or boxes it and answers the box's address
    /// (`boxStream`).
    Effect(Type),
    /// The head of a `for` over a stream: advances the receiver in place and
    /// answers whether an element came. A read of the stream at the call's
    /// own name is that element.
    Pulls,
    /// A host wait, always awaited: the operands at their types start the
    /// host's operation, and the call returns the stated type once the host's
    /// `__vyrn_wake` delivers it (`std/task`'s run queue): `Unit`, or a
    /// `String` the host wrote into the module, which the call owns.
    HostWait(Type),
    /// `hostResume(root, frame)`: one more step of the task the host started
    /// at `root`, a call of the emitter's dispatcher over the roots.
    Resumes,
    /// `taskId`, `taskTake`, `taskFree` and `taskLeave`: the block of a task
    /// `fork` started.
    Tasks,
    /// `std/parallel`'s blocks: `blockFor` and `blockPut` move a value of any type into
    /// one, and `blockMoved` reads one another instance made.
    Blocks,
    /// `std/bytes`'s `numberAt(b, at)`: the little-endian number at byte `at` of `b`, in one
    /// load of the result type's size. It checks nothing: the clause of `readUInt`, its one
    /// caller, holds the bytes inside `b`.
    Loads,
    /// `std/generator/checked-code`'s `translated(f, with)`: the bytes the translator `with` makes of `f`'s
    /// checked code while the program compiles.
    Translated,
    /// `std/generator/checked-code`'s `translates(f, with)`: whether the translator `with` takes `f`, which only
    /// a claim of a `where` clause asks.
    Translates,
    /// A call of what the generator this names writes for the call's type argument
    /// ([`crate::gen::derive`]), as `toJson`'s is.
    Written(&'static str),
    /// `std/gpu`'s `runLanes(n, device, how, f, code, host)`: the results of a device's lanes of `f`,
    /// which `code` computes, or an empty array with room for them where none ran it. `host` is
    /// the library's function that passes the work to the device.
    Kernels,
    /// `std/gpu`'s `laneTurns(device, with, host)`: the `jobs` of a loop whose turns are a
    /// device's lanes, a number below 0 that says which device's and which translator writes
    /// them.
    DeviceTurns,
    /// An operation of `std/gpu/kernels` on an array a device holds.
    Away(Away),
    /// `std/gpu/kernels`'s `claim(xs, i)`: a turn of a `parallel` loop may store element `i` of `xs`
    /// with no proof that no other turn does, because the caller finds out after the loop. It
    /// has no code.
    Claims,
    /// An interpolation's join: two or more operands at `String`, read and
    /// copied in order into one fresh `String`, allocated once. `@strAppend`
    /// joins too, and the store after it puts the result where its first
    /// operand came from: if that store releases what the place held, the
    /// runtime grows that buffer instead.
    Joins,
}

/// Returns the seeded row for the name a call site carries.
pub fn signature(name: &str) -> Option<&'static Function> {
    builtin(name)?.sig.as_ref()
}

/// Returns the row a call site is type-checked against, as a user declaration
/// would be, or `None` for an inert row: a lending one, or one with a `Unit`
/// parameter (no builtin takes a real `Unit`, so the spelling is the marker).
pub fn checkable(name: &str) -> Option<&'static Function> {
    let f = signature(name)?;
    (!lends(name) && !f.params.iter().any(|p| p.ty == Type::Unit)).then_some(f)
}

/// Returns each row's name and result type for [`crate::declared`], skipping a
/// lending row and a bare type-parameter result, which that reading cannot
/// solve.
pub fn returns() -> impl Iterator<Item = (&'static str, &'static Type)> {
    all()
        .filter(|f| !lends(&f.name) && !matches!(f.ret, Type::Param(_)))
        .map(|f| (f.name.as_str(), &f.ret))
}

/// The capability parameter `i` of `name` declares.
pub fn capability(name: &str, i: usize) -> Option<Capability> {
    match signature(name) {
        Some(f) => f.params.get(i).map(|p| p.capability),
        None => (builtin(name)?.changes == Some(i)).then_some(Capability::Modify),
    }
}

/// Whether `name` rebuilds its receiver: the first parameter has the result's
/// type and that type is a container (`push`, `reserve`, `tally`), so the call
/// takes the receiver. `core::call` asks it and marks the write-back exception
/// the kernel reads.
pub fn rebuilds(name: &str) -> bool {
    let Some(f) = signature(name) else {
        return false;
    };
    f.params.first().is_some_and(|p| p.ty == f.ret)
        && matches!(
            f.ret,
            Type::App(Head::Intrinsic(Intrinsic::Array), _)
                | Type::App(Head::Intrinsic(Intrinsic::BoundedArray), _)
                | Type::App(Head::Intrinsic(Intrinsic::Map), _)
        )
}

/// Whether the result of `name` points into one of its arguments: the row's
/// body yields [`ELEM`] of a parameter. Only `at` and `atSet` do.
pub fn lends(name: &str) -> bool {
    let Some(f) = signature(name) else {
        return false;
    };
    matches!(
        f.body.written().and_then(|b| b.stmts.last()),
        Some(Stmt::Return { value: Some(Expr::Call { name, args, .. }), .. })
            if name == ELEM
                && matches!(args.first(), Some(Expr::Var { name: v, .. })
                    if f.params.iter().any(|p| p.name == *v))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A prelude type brings what its fields hold, through the types between, and so does a
    /// builtin that answers one.
    #[test]
    fn a_prelude_type_brings_what_its_fields_hold() {
        let text = "type Issue = { values: Map<String, Int64> }\n\
                    type Invalid = { issues: Array<Issue> }\n\
                    type Validation<T> = { bad: Option<Invalid>, value: T }\n\
                    type Plain = { n: Int64 }\n";
        let decls = Box::leak(Box::new(super::section(text).type_decls));
        let held = super::holders_of(decls, super::builtins(), &|h| h == "Map");
        let [(head, names)] = &held[..] else {
            panic!("one type is held: {held:?}");
        };
        assert_eq!(*head, "Map");
        for n in ["Issue", "Invalid", "Validation", "fromJson"] {
            assert!(names.contains(&n), "{n} is not in {names:?}");
        }
        assert!(!names.contains(&"Plain"));
    }

    #[test]
    fn a_protocols_impls_parse_alone_as_in_the_whole() {
        let all = built_in_impls();
        let mut protocols: Vec<&str> = all.iter().map(|i| i.protocol.as_str()).collect();
        protocols.sort_unstable();
        protocols.dedup();
        for p in protocols {
            let whole: Vec<_> = (all.iter().filter(|i| i.protocol == p))
                .map(|i| (format!("{:?}", i.ty), i.methods.len() + i.places.len()))
                .collect();
            let alone: Vec<_> = (built_in_impls_of(p).iter())
                .map(|i| (format!("{:?}", i.ty), i.methods.len() + i.places.len()))
                .collect();
            assert_eq!(whole, alone, "the impls of {p}");
        }
    }

    /// The table [`resizes`] reads is the declarations' clauses. A clause the
    /// prover cannot read would state nothing, silently, so it fails here.
    /// The builtin the declaration `T.name`, or the protocol member `name`,
    /// states: the row its method spelling defaults to, else the row of that
    /// name (`bytes`).
    fn declared_row(name: &str) -> Option<&'static str> {
        let name = crate::ast::owner_of(name).map_or(name, |(_, f)| f);
        let at = format!("@{name}");
        builtin(&at).or_else(|| builtin(name)).map(|b| b.name)
    }

    #[test]
    fn the_method_resizes_are_fresh() {
        // What holds at every key is the fact judgment's (`Map.remove`,
        // `Map.keys`), and states no length.
        let keyed = |f: &Function| {
            use crate::core::check::{carries, frames};
            let (decls, orders) = (
                crate::hash::QuickMap::default(),
                crate::order::Names::default(),
            );
            frames(f, &decls, &orders).is_ok_and(|fs| !fs.is_empty())
                || !carries(f, &decls, &orders).is_empty()
        };
        let clauses = || methods().filter(|f| f.ret_clause.is_some() && !keyed(f));
        let names: Vec<&str> = clauses().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Array.reserve",
                "Array.clear",
                "Array.copyFrom",
                "Array.append",
                "Array.push",
                "Array.pop",
                "Array.swapRemove",
                "BoundedArray.push",
                "BoundedArray.pop",
                "BoundedArray.swapRemove",
                "Array.replace",
                "BoundedArray.replace",
                "ArrayN.replace"
            ]
        );
        // A prelude protocol member with a clause, as the function its
        // builtin row calls, with `self` its one parameter.
        let tokens = crate::lexer::lex(PRELUDE_SRC).expect("the prelude lexes");
        let protocols = crate::parser::parse_bare(tokens).0.protocols;
        let self_ = |name: &str| {
            let row = declared_row(name)
                .and_then(builtin)
                .and_then(|b| b.sig.as_ref());
            let ty = row.and_then(|f| f.params.first()).map(|p| p.ty.clone());
            vec![Param::synth(
                "self",
                ty.unwrap_or(Type::Param("Self".into())),
            )]
        };
        // The language alone calls a member with no row, and reads its clause there.
        let members: Vec<Function> = (protocols.iter().flat_map(|p| &p.methods))
            .filter(|m| declared_row(&m.name).is_some())
            .filter_map(|m| {
                Some(Function {
                    ret_clause: Some(m.clause.clone()?),
                    ..Function::synth(&m.name, self_(&m.name), m.ret.clone(), Vec::new())
                })
            })
            .collect();
        let mut fresh = String::from(HEADER);
        let mut written: Vec<(&str, String)> = Vec::new();
        for f in clauses().cloned().chain(members) {
            let f = &f;
            let row = declared_row(&f.name).expect("a builtin's row");
            let decls = crate::hash::QuickMap::default();
            let orders = crate::order::Names::default();
            let e = crate::core::check::Ensures::of(f, &decls, &orders, &f.name);
            let e = e.expect("a clause the prover reads");
            let length = Some(LENGTH);
            // A String receiver's length is its `byteLength`.
            let of = match f.params.first().map(|p| &p.ty) {
                Some(ref t) if t.is_string() => Some(BYTE_LENGTH),
                _ => length,
            };
            let one = |c: usize| move |d: usize| d == c;
            let shift = |e: &crate::core::check::Ensures, c: usize| {
                (e.grows(0, length, of, &one(c))).or_else(|| e.moves(0, length, &one(c)))
            };
            // A clause that states no shift of the receiver's length in some
            // case states none (`clear`, `copyFrom`): a flow states the length.
            let cases: Vec<String> = (e.iter())
                .flat_map(|e| (0..e.cases()).map(move |c| (e, c)))
                .map(|(e, c)| Some(format!("({:?}, {:?})", e.needs(c, 0, length), shift(e, c)?)))
                .collect::<Option<_>>()
                .unwrap_or_default();
            let flows: Vec<String> = (crate::core::check::flows(f, &decls, &orders).iter())
                .map(|f| format!("super::Flow::{f:?}"))
                .collect();
            assert!(
                !(cases.is_empty() && flows.is_empty()),
                "`{}` states nothing the prover reads",
                f.name
            );
            // One row has one entry: every owner's clause states the same.
            let line = format!(
                "    ({row:?}, &[{}], &[{}]),\n",
                cases.join(", "),
                flows.join(", ")
            );
            match written.iter().find(|(r, _)| *r == row) {
                Some((_, first)) => assert_eq!(*first, line, "`{}` states another row", f.name),
                None => {
                    fresh += &line;
                    written.push((row, line));
                }
            }
        }
        fresh += "];\n\n#[rustfmt::skip]\npub static ITEMS: &[(&str, usize, &[&str])] = &[\n";
        for f in methods() {
            let (decls, orders) = (
                crate::hash::QuickMap::default(),
                crate::order::Names::default(),
            );
            for flow in crate::core::check::flows(f, &decls, &orders) {
                if let Flow::Items { from } = flow {
                    let row = declared_row(&f.name).expect("a builtin's row");
                    let bounds = f.clause_bounds.iter().flat_map(|(_, bs)| bs);
                    let bounds: Vec<_> = bounds.map(|b| &b.protocol).collect();
                    fresh += &format!("    ({row:?}, {from}, &{bounds:?}),\n");
                }
            }
        }
        fresh += "];\n";
        pin_table("src/prelude/resizes.rs", &fresh);
    }

    /// The [`Spec`] a builtin method's declaration states, from its receiver,
    /// its capability and its result alone; `None` for one no rule classifies.
    /// `owners` are the receiver types every declaration of the name is on.
    fn derived_spec(f: &Function, owners: &[Type]) -> Option<Spec> {
        let recv = f.params.first()?;
        Some(match (&recv.ty, recv.capability) {
            (t, _) if crate::vector::of(t).is_some() => Spec::Lanes,
            (_, Capability::Consume) => Spec::Effect(f.ret.clone()),
            (t, _) if t.is_scalar() && f.params.len() == 1 && f.ret == *t => {
                Spec::Unary(owners.to_vec())
            }
            (_, Capability::Modify) => Spec::Removes,
            (t, _) if f.ret == *t => Spec::Rebuilds,
            (_, _) if f.ret.is_scalar() => Spec::Finds,
            (_, _) => Spec::Builds,
        })
    }

    /// Rust that builds `t`, for a table a test writes.
    fn type_code(t: &Type) -> String {
        match t {
            Type::Int => "Type::Int".into(),
            Type::Float => "Type::Float".into(),
            Type::Float32 => "Type::Float32".into(),
            Type::Bool => "Type::Bool".into(),
            ref t if t.is_string() => "Type::string()".into(),
            Type::Unit => "Type::Unit".into(),
            Type::IntN { bits, signed } => {
                format!("Type::IntN {{ bits: {bits}, signed: {signed} }}")
            }
            Type::Param(p) => format!("Type::Param({p:?}.into())"),
            t if let (Some(signed), Some((_, n))) = (t.open_int(), t.int_size()) => {
                let p = n.as_param().expect("a size the table can spell");
                format!("Type::sized({signed}, Norm::param({p:?}))")
            }
            ref arr_ty if let Some(e) = arr_ty.array_of() => {
                format!("Type::array({})", type_code(e))
            }
            ref map_ty if let Some((k, v)) = map_ty.map_of() => {
                format!("Type::map({}, {})", type_code(k), type_code(v))
            }
            Type::App(Head::Decl(n), args) => {
                let args: Vec<String> = (args.iter())
                    .map(|a| type_code(a.ty().expect("a type argument the table can spell")))
                    .collect();
                format!("Type::app({n:?}, [{}])", args.join(", "))
            }
            other => panic!("a type the table cannot spell: {other:?}"),
        }
    }

    /// Rust that builds `s`, for [`METHODS`].
    fn spec_code(s: &Spec) -> String {
        match s {
            Spec::Lanes => "Spec::Lanes".into(),
            Spec::Removes => "Spec::Removes".into(),
            Spec::Rebuilds => "Spec::Rebuilds".into(),
            Spec::Finds => "Spec::Finds".into(),
            Spec::Effect(t) => format!("Spec::Effect({})", type_code(t)),
            Spec::Builds => "Spec::Builds".into(),
            Spec::Unary(ts) => {
                let ts: Vec<String> = ts.iter().map(type_code).collect();
                format!("Spec::Unary(vec![{}])", ts.join(", "))
            }
            other => panic!("a Spec no declaration derives: {other:?}"),
        }
    }

    /// The first paragraph of `doc` on one line, as a table holds it.
    fn one_line(doc: &str) -> String {
        let first = doc.split("\n\n").next().unwrap_or_default();
        first.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// [`METHODS`] is every builtin method's declaration in its home: its
    /// owner, its spelling, the row a call becomes, what the editor shows and
    /// the [`Spec`] [`derived_spec`] reads from it.
    #[test]
    fn the_method_table_is_fresh() {
        let sp = crate::ast::Spellings::default();
        let mut fresh = String::from(METHODS_HEADER);
        for f in methods() {
            let (owner, name) = crate::ast::owner_of(&f.name).expect("an owned name");
            let row = declared_row(&f.name)
                .and_then(builtin)
                .expect("a builtin's row");
            let mut owners: Vec<Type> = (methods())
                .filter(|g| crate::ast::owner_of(&g.name).is_some_and(|(_, n)| n == name))
                .map(|g| g.params[0].ty.clone())
                .collect();
            // The order `UnaryOperand` names them in: the wider float first, the
            // narrower integer first and the signed before the unsigned.
            owners.sort_by_key(|t| match t {
                Type::Float => 0,
                Type::Float32 => 1,
                Type::IntN { bits, signed } => 2 * u32::from(*bits) + u32::from(!signed),
                _ => 2 * 64,
            });
            let derived = derived_spec(f, &owners).expect("a declaration a rule classifies");
            let spec = spec_code(&derived);
            let doc = f.doc.as_deref().map(one_line).unwrap_or_default();
            let bare = Function {
                ret_clause: None,
                ..f.clone()
            };
            let sig = crate::symbols::function_detail(&bare, &sp);
            let at = row_of(row.name).expect("a row's index");
            fresh += &format!(
                "    Method {{ owner: {owner:?}, name: {name:?}, row: {at}, detail: {sig:?}, doc: {doc:?}, spec: || {spec} }},\n"
            );
        }
        fresh += "];\n";
        pin_table("src/prelude/methods.rs", &fresh);
    }

    const METHODS_HEADER: &str = "// Written by prelude::tests::the_method_table_is_fresh from the std homes.\n// Do not edit: the test fails when this file differs from a fresh run, and\n// VYRN_PIN=write rewrites it.\n\nuse super::{Method, Spec};\nuse crate::ast::{Norm, Type};\n\n#[rustfmt::skip]\npub static METHODS: &[Method] = &[\n";

    /// Holds the table at `rel`, under the crate, to `fresh`; `VYRN_PIN=write`
    /// rewrites it.
    fn pin_table(rel: &str, fresh: &str) {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(rel);
        match std::env::var("VYRN_PIN").as_deref() {
            Ok("write") => std::fs::write(&path, fresh).expect("the table writes"),
            _ => assert_eq!(
                std::fs::read_to_string(&path).ok().as_deref(),
                Some(fresh),
                "VYRN_PIN=write rewrites it"
            ),
        }
    }

    /// The text of each std module, with the path an import names after `std/`.
    fn std_files() -> Vec<(String, String)> {
        let std_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../std");
        (crate::laws::std_modules(&std_dir)
            .expect("the std tree")
            .into_iter())
        .map(|(name, path)| {
            (
                name,
                std::fs::read_to_string(path).expect("a std module reads"),
            )
        })
        .collect()
    }

    /// Each std module, parsed.
    fn std_modules() -> Vec<(String, crate::ast::Program)> {
        (std_files().into_iter())
            .map(|(name, src)| {
                let tokens = crate::lexer::lex(&src).expect("a std module lexes");
                (name, crate::parser::parse_accum(tokens).0)
            })
            .collect()
    }

    /// `build.rs` read each `export intrinsic type` of std as the parser reads it.
    /// A type that only the modules beside its own may import is no home.
    #[test]
    fn the_type_homes_are_fresh() {
        let mut fresh = Vec::new();
        for (stem, program) in std_modules() {
            let ctor = |t: &str| {
                (program.impls.iter()).any(|i| {
                    crate::types::type_key(&i.ty).is_some_and(|k| k == t)
                        && (program.every_protocol(|n| n == i.protocol)).any(|(_, p)| p.is_ctor())
                })
            };
            let inherent = |t: &str| {
                (program.functions.iter())
                    .any(|f| crate::ast::owner_of(&f.name).is_some_and(|(o, _)| o == t))
            };
            let declared = (program.type_decls.iter())
                .filter(|t| t.exported && t.export_to.is_empty())
                .filter(|t| ctor(&t.name) || inherent(&t.name))
                .map(|t| (t.name.clone(), format!("std/{stem}")));
            let exported = (program.intrinsic_types.iter()).filter(|t| t.exported);
            fresh.extend(exported.map(|t| (t.name.clone(), format!("std/{stem}"))));
            fresh.extend(declared);
            let given = type_decls().iter().filter(|t| inherent(&t.name));
            fresh.extend(given.map(|t| (t.name.clone(), format!("std/{stem}"))));
        }
        fresh.sort();
        let built: Vec<(String, String)> = (TYPE_HOMES.iter())
            .map(|(t, spec)| (t.to_string(), spec.to_string()))
            .collect();
        assert_eq!(built, fresh, "touch vyrn-frontend/build.rs to rerun it");
        let mut fresh = Vec::new();
        for (stem, program) in std_modules() {
            if TYPE_HOMES
                .iter()
                .any(|(_, spec)| *spec == format!("std/{stem}"))
            {
                let owned = (program.functions.iter())
                    .filter(|f| !declares_method(f) && !f.is_short())
                    .filter_map(|f| crate::ast::owner_of(&f.name));
                fresh.extend(owned.map(|(t, f)| (t.to_string(), f.to_string())));
                for imp in program.impls.iter().filter(|i| !i.is_built_in()) {
                    let key = crate::types::type_key(&imp.ty).expect("an impl head has a key");
                    let spec = format!("std/{stem}");
                    // `loader::home_mentions` links only the home of a
                    // receiver's type, so a home implements only its own, or
                    // a protocol it declares, which a program reaches through it.
                    let declares = program.protocols.iter().any(|p| p.name == imp.protocol);
                    let home = TYPE_HOMES.iter().find(|(t, _)| *t == key);
                    assert!(
                        declares || home.is_none_or(|(_, s)| *s == spec),
                        "{spec} implements {key}, another home's type"
                    );
                    if home.is_none_or(|(_, s)| *s != spec) {
                        continue;
                    }
                    // A member without `self` is reached as `Array.wrap` alone.
                    let rows = (imp.methods.iter().chain(&imp.places))
                        .filter(|m| m.params.first().is_some_and(|p| p.name == "self"))
                        .map(|m| (key.to_string(), m.name.to_string()));
                    if program.globals.is_empty() {
                        fresh.extend(rows);
                    }
                }
            }
        }
        fresh.sort();
        let built: Vec<(String, String)> = (TYPE_HOME_FNS.iter())
            .map(|(t, f)| (t.to_string(), f.to_string()))
            .collect();
        assert_eq!(built, fresh, "touch vyrn-frontend/build.rs to rerun it");
    }

    /// [`BUILT_IN`] is each impl of std whose members are intrinsic: a
    /// prelude protocol, every member of it and nothing else. [`KEYED`] is
    /// the key and the item of each `at` and `atSet` among them.
    #[test]
    fn the_built_in_impls_are_fresh() {
        let (mut rows, mut keyed) = (Vec::new(), Vec::new());
        for (stem, program) in std_modules() {
            for imp in program.impls.iter().filter(|i| i.is_built_in()) {
                // A protocol std declares for its own built-in impls is no
                // row: no program names it ([`built_in_methods`]).
                if let Some(own) = program.protocols.iter().find(|p| p.name == imp.protocol) {
                    let mut got: Vec<&str> = imp.methods.iter().map(|f| f.name.as_str()).collect();
                    let mut want: Vec<&str> = own.methods.iter().map(|m| m.name.as_str()).collect();
                    (got.sort(), want.sort());
                    assert_eq!(
                        got, want,
                        "std/{stem}: impl {} for {}",
                        imp.protocol, imp.ty
                    );
                    continue;
                }
                let p = protocol_named(&[], &imp.protocol)
                    .map(protocol)
                    .unwrap_or_else(|| {
                        panic!("std/{stem}: {} is no prelude protocol", imp.protocol)
                    });
                let mut got: Vec<&str> = (imp.methods.iter().chain(&imp.places))
                    .inspect(|f| assert!(f.is_intrinsic, "std/{stem}: {} has a body", f.name))
                    .map(|f| f.name.as_str())
                    .collect();
                let mut want: Vec<&str> = p.methods.iter().map(|m| m.name.as_str()).collect();
                (got.sort(), want.sort());
                assert_eq!(
                    got, want,
                    "std/{stem}: impl {} for {}",
                    imp.protocol, imp.ty
                );
                let key = crate::types::home_key(&imp.ty).expect("a built-in type has a home key");
                let sizes = crate::types::served_keys(&imp.ty).skip(1);
                for key in std::iter::once(key.clone()).chain(sizes) {
                    rows.push(format!("(\"{}\", \"{key}\")", imp.protocol));
                }
                let Some(member) = [Role::Index, Role::IndexStore]
                    .into_iter()
                    .find(|r| r.name() == imp.protocol)
                    .map(|r| r.member(0))
                else {
                    continue;
                };
                let f = (imp.methods.iter().chain(&imp.places))
                    .find(|f| f.name == member)
                    .expect("the member");
                let args: Vec<&Type> = imp.ty.children().collect();
                let part = |t: &Type| match args.iter().position(|a| *a == t) {
                    Some(i) => format!("Part::Arg({i})"),
                    None => match args.iter().position(|a| Type::option((*a).clone()) == *t) {
                        Some(i) => format!("Part::OptionOf({i})"),
                        None if t.children().next().is_none() => format!("Part::Of(Type::{t:?})"),
                        None => panic!("std/{stem}: {member} spells {t}"),
                    },
                };
                keyed.push(format!(
                    "(\"{}\", \"{key}\", {}, {})",
                    imp.protocol,
                    part(&f.params[1].ty),
                    part(&f.ret)
                ));
            }
        }
        rows.sort();
        keyed.sort();
        let fresh = format!(
            "{BUILT_IN_HEADER}{}];

#[rustfmt::skip]
pub static KEYED: &[(&str, &str, Part, Part)] = &[{}];
",
            rows.join(", "),
            keyed.join(", ")
        );
        pin_table("src/prelude/built_in.rs", &fresh);
    }

    /// [`limits`] is the `where` of each `intrinsic type` of std that states one,
    /// read from source because the parser keeps none.
    #[test]
    fn the_limits_are_fresh() {
        let mut rows = Vec::new();
        for (_, src) in std_files() {
            let Ok(tokens) = crate::lexer::lex(&src) else {
                continue;
            };
            let Ok(program) = crate::parser::parse(tokens) else {
                continue;
            };
            for t in program.intrinsic_types {
                let Some(limit) = &t.limit else { continue };
                let params: Vec<String> = t.type_params.iter().map(|p| p.to_string()).collect();
                let text = format!(
                    "type {}<{}> = Int64 where {}",
                    t.name,
                    params.join(", "),
                    crate::checker::pred_summary(limit)
                );
                rows.push((t.name, text));
            }
        }
        rows.sort();
        let mut out = String::from(LIMITS_HEADER);
        for (name, text) in rows {
            out.push_str(&format!("    ({name:?}, {text:?}),\n"));
        }
        out.push_str("];\n");
        pin_table("src/prelude/limits.rs", &out);
    }

    const LIMITS_HEADER: &str = "// Written by prelude::tests::the_limits_are_fresh from the std homes.\n// Do not edit: the test fails when this file differs from a fresh run, and\n// VYRN_PIN=write rewrites it.\n\n/// Each `intrinsic type` whose declaration states a `where` on its parameters, by\n/// name, as the declaration a program would write.\n#[rustfmt::skip]\npub const LIMITS: &[(&str, &str)] = &[\n";

    /// [`layouts`] is the fields of each `intrinsic type` of std that states
    /// them, in declared order, with one index constant per field. They are
    /// read from source because the parser skips them.
    #[test]
    fn the_layouts_are_fresh() {
        type Declared = (String, Vec<String>, Vec<(String, String)>);
        let mut types: Vec<Declared> = Vec::new();
        for (_, src) in std_files() {
            // Without the comment lines, so a field may have a note of its own.
            let code: Vec<&str> = (src.lines())
                .filter(|l| !l.trim_start().starts_with("//"))
                .collect();
            let code = code.join("\n");
            for (at, _) in code.match_indices("intrinsic type ") {
                let (head, body) = match code[at..].split_once(['{', '\n']) {
                    Some((head, body)) if code[at + head.len()..].starts_with('{') => (head, body),
                    _ => continue,
                };
                let head = &head["intrinsic type ".len()..];
                let name = head.split(['<', ' ']).next().unwrap_or(head).to_string();
                let body = body.split_once('}').expect("a field list ends").0;
                // A field ends at a comma outside `<..>`.
                let mut depth = 0;
                let ends = |c: char| {
                    depth += i32::from(c == '<') - i32::from(c == '>');
                    c == ',' && depth == 0
                };
                let fields = (body.split(ends))
                    .filter(|f| !f.trim().is_empty())
                    .map(|f| f.split_once(':').expect("a field `name: Type`"))
                    .map(|(n, ty)| (n.trim().to_string(), ty.trim().to_string()))
                    .collect();
                let params = (head.split_once('<').map_or("", |(_, p)| p))
                    .split([',', '>'])
                    .map(|p| p.split(':').next().unwrap_or(p).trim().to_string())
                    .collect();
                types.push((name, params, fields));
            }
        }
        types.sort();
        let mut out = String::from(LAYOUTS_HEADER);
        let mut named = String::new();
        let mut columns = String::new();
        for (name, params, fields) in types {
            for (f, ty) in &fields {
                let of = (ty.strip_prefix("Addr<")).and_then(|t| t.strip_suffix('>'));
                if let Some(of) = of {
                    let arg = params.iter().position(|p| p == of);
                    let arg = arg.expect("a column holds a type parameter");
                    columns.push_str(&format!("    (\"{name}\", \"{f}\", {arg}),\n"));
                }
            }
            let snake: String = (name.chars().enumerate())
                .flat_map(|(i, c)| {
                    let cut = (i > 0 && c.is_ascii_uppercase()).then_some('_');
                    cut.into_iter()
                        .chain(std::iter::once(c.to_ascii_lowercase()))
                })
                .collect();
            let last = fields.len() - 1;
            let parts: Vec<String> = (fields.iter().enumerate())
                .map(|(i, (f, ty))| {
                    let leaf = |ty: &str| match ty {
                        "UInt8" => Some("Leaf::I8"),
                        "Int32" => Some("Leaf::I32"),
                        "Int64" => Some("Leaf::I64"),
                        _ => None,
                    };
                    let run = (ty.strip_prefix("Array<"))
                        .and_then(|r| r.strip_suffix('>')?.split_once(", "))
                        .map(|(of, n)| (of, leaf(of), n));
                    match (leaf(ty), run) {
                        _ if ty == "Addr" || ty.starts_with("Addr<") => {
                            "LayoutPart::Addr".to_string()
                        }
                        (_, Some(("Addr", _, n))) => format!("LayoutPart::Addrs({n})"),
                        (Some(l), _) => format!("LayoutPart::One({l})"),
                        (_, Some((_, Some(l), n))) => format!("LayoutPart::Many({l}, {n})"),
                        _ if i == last => "LayoutPart::Inline".to_string(),
                        _ => panic!("{name}.{f} is {ty}: only the last field is inline"),
                    }
                })
                .collect();
            out.push_str(&format!("\n/// `{name}`.\npub mod {snake} {{\n"));
            let parts = parts.join(", ");
            let uses = match parts.contains("Leaf::") {
                true => "{LayoutPart, Leaf}",
                false => "LayoutPart",
            };
            out.push_str(&format!("    use super::{uses};\n"));
            out.push_str(&format!(
                "    pub const PARTS: &[LayoutPart] = &[{parts}];\n"
            ));
            for (i, (f, _)) in fields.iter().enumerate() {
                let f = f
                    .chars()
                    .fold(String::new(), |s, c| match c.is_ascii_uppercase() {
                        true => s + "_" + &c.to_string(),
                        false => s + &c.to_ascii_uppercase().to_string(),
                    });
                out.push_str(&format!("    pub const {f}: usize = {i};\n"));
            }
            out.push_str("}\n");
            let names: Vec<String> = fields.iter().map(|(f, _)| format!("{f:?}")).collect();
            let names = names.join(", ");
            named.push_str(&format!("    (\"{name}\", &[{names}], {snake}::PARTS),\n"));
        }
        out.push_str(
            "\n/// Each type by name, with its fields' names and parts in declared order.\n",
        );
        out.push_str("pub const NAMED: &[(&str, &[&str], &[LayoutPart])] = &[\n");
        out.push_str(&named);
        out.push_str("];\n");
        out.push_str(
            "\n/// Each field that holds the address of a column, `vals: Addr<V>`: the type, the\n\
             /// field, and which type argument the column's elements have.\n",
        );
        out.push_str("pub const COLUMNS: &[(&str, &str, usize)] = &[\n");
        out.push_str(&columns);
        out.push_str("];\n");
        pin_table("src/prelude/layouts.rs", &out);
    }

    const LAYOUTS_HEADER: &str =
        "//! The run-time layout of each built-in type whose `intrinsic type`
//! declaration states its fields: the parts in declared order and the index
//! of each field. Written by prelude::tests::the_layouts_are_fresh from std.
//! Do not edit: the test fails when this file differs from a fresh run, and
//! VYRN_PIN=write rewrites it.

pub use super::LayoutPart;
pub use crate::layout::Leaf;
";

    const BUILT_IN_HEADER: &str =
        "// Written by prelude::tests::the_built_in_impls_are_fresh from std.
// Do not edit: the test fails when this file differs from a fresh run, and
// VYRN_PIN=write rewrites it.

use super::Part;
use crate::ast::Type;

#[rustfmt::skip]
pub static BUILT_IN: &[(&str, &str)] = &[";

    const HEADER: &str = "// Written by prelude::tests::the_method_resizes_are_fresh from the std homes\n// and the protocol members of prelude.vyrn. Do not edit: the test fails when\n// this file differs from a fresh run, and VYRN_PIN=write rewrites it.\n\n#[rustfmt::skip]\npub static RESIZES: &[(&str, &[super::Resize], &[super::Flow])] = &[\n";

    /// The order matters: the linker keeps the root module's copies, so a
    /// reordered prelude moves every declaration index. Anything but a type
    /// or a protocol here would enter every program.
    #[test]
    fn the_length_key_is_the_member_of_length() {
        assert_eq!(Role::Length.member(0), LENGTH);
        assert_eq!(Role::Bytes.member(1), BYTE_LENGTH);
    }

    #[test]
    fn the_prelude_declares_types_and_protocols_and_nothing_else() {
        let names: Vec<&str> = type_decls().iter().map(|t| t.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "IntVal",
                "StrVal",
                "BoolVal",
                "Value",
                "Template",
                "Issue",
                "RuleCheck",
                "Valid",
                "Invalid",
                "Validation",
                "Schema",
                "Origin",
                "ParamInfo",
                "FnInfo",
                "TypeInfo",
                "ModuleInterface",
                "MemberInfo",
                "ContractInfo",
                "TypeNode",
                "TypeRule",
                "RuleValue",
                "TypeMember",
                "CodeRun",
            ]
        );
        assert!(
            type_decls().iter().all(|t| t.line == 0 && !t.exported),
            "every prelude declaration is line 0 and unexported"
        );
        let protocols: Vec<&str> = protocols(&[]).map(|p| p.name.as_str()).collect();
        assert_eq!(
            protocols,
            [
                "Owned",
                "MustUse",
                "Scoped",
                "Show",
                "Hashable",
                "Fallible",
                "Copy",
                "Index",
                "IndexStore",
                "Iterate",
                "Length",
                "Eq",
                "Ord",
                "Add",
                "Sub",
                "Mul",
                "FromString",
                "Bytes",
                "FromNat",
                "Contains",
                "Lanes",
                "FromItems",
                "FromArray",
                "Div",
                "Rem",
                "BitAnd",
                "BitOr",
                "BitXor",
                "Shl",
                "Shr",
                "Neg",
                "BitNot",
                "AddAssign",
                "SubAssign",
                "MulAssign",
                "DivAssign",
                "RemAssign",
                "BitAndAssign",
                "BitOrAssign",
                "BitXorAssign",
                "ShlAssign",
                "ShrAssign",
                "NegAssign",
                "BitNotAssign",
                "Num",
                "Mappable",
                "Filterable",
                "Foldable",
                "Zip",
                "Chain",
                "Traverse",
                "GetOrInsert",
            ]
        );
        let p = prelude();
        assert!(
            p.functions.is_empty()
                && p.imports.is_empty()
                && p.impls.is_empty()
                && p.contracts.is_empty(),
            "the prelude declares something that is not a type or a protocol"
        );
    }

    /// The [`Ty`] that spells `t`, as source.
    fn ty_code(t: &Type) -> String {
        let list =
            |ts: &mut dyn Iterator<Item = &Type>| ts.map(ty_code).collect::<Vec<_>>().join(", ");
        match t {
            Type::Param(n) => format!("Ty::Param({n:?})"),
            Type::Named(n) if n == crate::ast::SELF => "Ty::Implementer".to_string(),
            Type::Named(n) => format!("Ty::Named({n:?})"),
            Type::App(Head::Param(h), args) => {
                let mut args = args.iter().map(|a| a.ty().expect("a type argument"));
                format!("Ty::App {{ head: {h:?}, args: &[{}] }}", list(&mut args))
            }
            Type::App(Head::Decl(h), args) => {
                let mut args = args.iter().map(|a| a.ty().expect("a type argument"));
                format!(
                    "Ty::Declared {{ head: {h:?}, args: &[{}] }}",
                    list(&mut args)
                )
            }
            Type::Fn(ps, r) => {
                format!(
                    "Ty::Fn {{ params: &[{}], ret: &{} }}",
                    list(&mut ps.iter()),
                    ty_code(r)
                )
            }
            t if t.array_of().is_some() => {
                format!("Ty::Array(&{})", ty_code(t.array_of().unwrap()))
            }
            Type::App(Head::Intrinsic(Intrinsic::ArrayN), args) => {
                let len = args[1]
                    .norm()
                    .and_then(|n| n.as_param().map(|n| n.to_string()));
                let len = len.expect("a length that is a constant parameter");
                let elem = ty_code(args[0].ty().expect("an element type"));
                format!("Ty::Inline {{ elem: &{elem}, len: {len:?} }}")
            }
            t => {
                assert!(
                    t.children().next().is_none(),
                    "a prelude signature spells {t}"
                );
                format!("Ty::Of(Type::{t:?})")
            }
        }
    }

    /// [`functions`] holds each declaration of `functions.vyrn`, and each has a row.
    #[test]
    fn the_function_table_is_fresh() {
        let source = include_str!("functions.vyrn");
        let tokens = crate::lexer::lex(source).expect("the declarations lex");
        let (program, errors) = crate::parser::parse_accum(tokens);
        assert!(errors.is_empty(), "{errors:?}");
        let mut fresh = String::from("// Written by prelude::tests::the_function_table_is_fresh from functions.vyrn.\n// Do not edit: the test fails when this file differs from a fresh run, and\n// VYRN_PIN=write rewrites it.\n\nuse super::{Declared, Ty};\nuse crate::ast::{Capability, Type};\nuse crate::effects::Effect;\n\n/// The declaration of the function `name`.\npub(super) fn declared(name: &str) -> Option<&'static Declared> {\n    FUNCTIONS.iter().find(|f| f.name == name)\n}\n\n#[rustfmt::skip]\nstatic FUNCTIONS: &[Declared] = &[\n");
        for f in &program.functions {
            assert!(builtin(&f.name).is_some(), "`{}` has no row", f.name);
            let binder: Vec<String> = (f.type_params.iter())
                .map(|p| format!("{:?}", p.name))
                .collect();
            let params: Vec<String> = (f.params.iter())
                .map(|p| {
                    let (name, cap) = (&p.name, p.capability);
                    format!("({name:?}, Capability::{cap:?}, {})", ty_code(&p.ty))
                })
                .collect();
            let effect = match &f.effects[..] {
                [] => "None".to_string(),
                [e] => {
                    let e = Effect::of_word(e).expect("an effect");
                    format!("Some(Effect::{e:?})")
                }
                more => panic!("`{}` has {} effects, and a row has one", f.name, more.len()),
            };
            fresh += &format!(
                "    Declared {{ name: {:?}, type_params: &[{}], params: &[{}], ret: {}, effect: {effect}, doc: {:?} }},\n",
                f.name.to_string(),
                binder.join(", "),
                params.join(", "),
                ty_code(&f.ret),
                f.doc.as_deref().map(one_line).expect("a doc"),
            );
        }
        fresh += "];\n";
        pin_table("src/prelude/functions.rs", &fresh);
    }

    /// [`PROTOCOLS`] is the prelude's protocol section as the parser reads
    /// it, each role names its protocol, and a lazy parse of one protocol
    /// equals the full parse.
    #[test]
    fn the_protocol_table_is_fresh() {
        let tokens = crate::lexer::lex(PRELUDE_SRC).expect("the prelude lexes");
        let parsed = crate::parser::parse_bare(tokens).0.protocols;
        let section = PRELUDE_SRC.find("\nprotocol ").expect("a protocol") + 1;
        let mut rows = String::new();
        for p in &parsed {
            let assoc: Vec<String> = (p.assoc.iter())
                .map(|(a, d)| match d {
                    Some(d) => format!("({a:?}, Some({}))", ty_code(d)),
                    None => format!("({a:?}, None)"),
                })
                .collect();
            let shown = (crate::implied::of(&parsed, p))
                .map_or("None".into(), |ns| format!("Some(&{ns:?})"));
            let requires: Vec<String> = p.requires.iter().map(|r| format!("{r:?}")).collect();
            rows += &format!(
                "    Protocol {{ name: {:?}, requires: &[{}], assoc: &[{}], ctor: {}, implied: {}, line: {}, members: &[\n",
                p.name,
                requires.join(", "),
                assoc.join(", "),
                p.is_ctor(),
                shown,
                p.line
            );
            for m in &p.methods {
                let recv = match &m.recv {
                    None => "None".to_string(),
                    Some(r) => format!(
                        "Some((Capability::{:?}, {}))",
                        r.cap,
                        r.ty.as_ref()
                            .map_or("None".into(), |t| format!("Some({})", ty_code(t)))
                    ),
                };
                let binder: Vec<String> = (m.type_params.iter())
                    .map(|tp| {
                        let bounds = m.type_bounds.get(&tp.name).into_iter().flatten();
                        let bounds: Vec<String> = bounds
                            .inspect(|b| {
                                assert!(b.fixes.is_empty(), "the table holds no fixed type")
                            })
                            .map(|b| format!("{:?}", b.protocol))
                            .collect();
                        let bounds = bounds.join(", ");
                        format!("({:?}, Kind::{:?}, &[{bounds}])", tp.name, tp.kind)
                    })
                    .collect();
                let params: Vec<String> = std::iter::zip(&m.params, &m.param_caps)
                    .zip(&m.names)
                    .map(|((t, c), n)| format!("({n:?}, {}, Capability::{c:?})", ty_code(t)))
                    .collect();
                let cap = |c: Option<Capability>| {
                    c.map_or("None".into(), |c| format!("Some(Capability::{c:?})"))
                };
                rows += &format!(
                    "        Member {{ name: {:?}, doc: {:?}, recv: {recv}, binder: &[{}], params: &[{}], ret: {}, result_cap: {}, line: {} }},\n",
                    m.name,
                    m.doc.as_deref().map(one_line).unwrap_or_default(),
                    binder.join(", "),
                    params.join(", "),
                    ty_code(&m.ret),
                    cap(m.result_cap),
                    m.line
                );
            }
            rows += "    ] },\n";
        }
        // `operator a > b => b.less(a)`: the names of the written operands are
        // the call's, in one order or the other.
        let mut signs = String::new();
        for (p, (written, call)) in
            (parsed.iter()).flat_map(|p| p.operators.iter().map(move |o| (p, o)))
        {
            let named = |e: &Expr| match e {
                Expr::Var { name, .. } => name.to_string(),
                e => panic!("an operand of an operator is a name, not {e:?}"),
            };
            let (sign, own) = match written {
                Expr::Unary { op, expr, .. } => (format!("Un(UnOp::{op:?})"), vec![named(expr)]),
                Expr::Binary { op, lhs, rhs, .. } => {
                    (format!("Bin(BinOp::{op:?})"), vec![named(lhs), named(rhs)])
                }
                e => panic!("no operator: {e:?}"),
            };
            let (negate, call) = match call {
                Expr::Unary {
                    op: crate::ast::UnOp::Not,
                    expr,
                    ..
                } => (true, &**expr),
                e => (false, e),
            };
            let Expr::Call { name, args, .. } = call else {
                panic!("an operator calls a member, not {call:?}");
            };
            let member = p.methods.iter().find(|m| m.name == *name);
            let recv = member.and_then(|m| m.recv.as_ref()).expect("a receiver");
            let in_place = recv.cap == Capability::Modify;
            let args: Vec<String> = args.iter().map(named).collect();
            let swap = args != own;
            assert!(!swap || args.iter().rev().eq(&own), "{name} takes {own:?}");
            signs += &format!(
                "    Operator {{ sign: Sign::{sign}, protocol: {:?}, member: {:?}, swap: {swap}, negate: {negate}, in_place: {in_place} }},\n",
                p.name,
                name.to_string()
            );
        }
        let fresh = format!(
            "{PROTOCOLS_HEADER}pub const SECTION: usize = {section};\n\npub const COUNT: usize = {};\n\n#[rustfmt::skip]\npub static PROTOCOLS: [Protocol; COUNT] = [\n{rows}];\n\n#[rustfmt::skip]\npub static OPERATORS: &[Operator] = &[\n{signs}];\n",
            parsed.len()
        );
        pin_table("src/prelude/protocols.rs", &fresh);
        // The table holds no clause: [`flows`] holds what one states.
        for (i, p) in parsed.iter().enumerate().take(PROTOCOLS.len()) {
            let mut p = p.clone();
            p.methods.iter_mut().for_each(|m| {
                m.clause = None;
                m.doc = m.doc.as_deref().map(one_line);
            });
            // Nor a derivation: [`derives`] parses those when a type asks.
            p.derives.clear();
            p.operators.clear();
            assert_eq!(protocol(i), &p);
        }
        use Role::*;
        let roles = [
            Owned, MustUse, Scoped, Show, Hashable, Fallible, Copy, Index, IndexStore, Iterate,
            Length, Eq, Ord, Add, Sub, Mul, FromString, Bytes, FromNat, Contains, Lanes, FromItems,
            FromArray,
        ];
        let names: Vec<&str> = PROTOCOLS.iter().map(|p| p.name).take(roles.len()).collect();
        assert_eq!(roles.map(|r| r.name()).to_vec(), names);
    }

    const PROTOCOLS_HEADER: &str = "// Written by prelude::tests::the_protocol_table_is_fresh from prelude.vyrn.\n// Do not edit: the test fails when this file differs from a fresh run, and\n// VYRN_PIN=write rewrites it.\n\nuse super::{Member, Operator, Protocol, Ty};\nuse crate::ast::{BinOp, Capability, Kind, Sign, Type, UnOp};\n\n/// The byte offset of the prelude's first protocol: a compile parses the text\n/// before it.\n#[rustfmt::skip]\n";

    /// A pass that removes a bounds check reads the shape map; an array row
    /// that resizes and states none makes it forget every length. A row that
    /// says it changes its array states one too. A copy states that it keeps
    /// its receiver's positions, but for one that runs an `impl Copy`, which
    /// may answer anything.
    #[test]
    fn every_array_resizing_row_states_its_shape_map() {
        let answered = ["@copyParts", "@copyFromParts"];
        for b in builtins().iter().filter(|b| !answered.contains(&b.name)) {
            let resizes = matches!(b.spec, Some(Spec::Rebuilds | Spec::Removes))
                && b.sig
                    .as_ref()
                    .and_then(|f| f.params.first())
                    .is_some_and(|p| {
                        matches!(p.ty, Type::App(Head::Intrinsic(Intrinsic::Array), _))
                    });
            assert_eq!(
                resizes || b.spec == Some(Spec::OwnType) || b.changes == Some(0),
                b.shape() != ShapeMap::Unknown,
                "`{}` resizes an array: {resizes}",
                b.name
            );
        }
    }

    /// A typed row admits only counts its parameters cover.
    #[test]
    fn every_typed_row_counts_within_its_parameters() {
        for b in builtins() {
            let Some(t) = &b.typed else { continue };
            let counts = b.arity.as_ref().map(|a| a.counts);
            let fits = counts.is_some_and(|c| c.iter().all(|&k| k <= t.params.len()));
            assert!(
                fits && t.stops <= t.params.len(),
                "`{}` counts past its parameters",
                b.name
            );
        }
    }

    #[test]
    fn exactly_two_rows_are_views() {
        let views: Vec<&str> = all()
            .map(|f| f.name.as_str())
            .filter(|n| lends(n))
            .collect();
        assert_eq!(views, vec!["@at", "atSet"]);
        assert!(
            lends(crate::project::AT),
            "the call site's name reaches `at`"
        );
    }

    #[test]
    fn the_folded_return_types_are_on_the_rows() {
        let rets: Vec<(&str, String)> = returns().map(|(n, t)| (n, t.to_string())).collect();
        let of = |n: &str| {
            rets.iter()
                .find(|(k, _)| *k == n)
                .map(|(_, t)| t.clone())
                .unwrap_or_else(|| panic!("`{n}` answers no return type"))
        };
        assert_eq!(of("@concat"), "String");
        assert_eq!(of("@str"), "String");
        assert_eq!(of("@keys"), "Array<K>");
        assert_eq!(of("@push"), "Array<T>");
        assert_eq!(of("bytes"), "Array<UInt8>");
        // A lending row and a bare type-parameter result do not answer.
        for held in ["@at", "atSet", "blackBox", "@swapRemove"] {
            assert!(
                !rets.iter().any(|(k, _)| *k == held),
                "`{held}` declares an inert return type and may not answer for a call"
            );
        }
    }

    /// Every reserved name that allocates a result a signature can spell
    /// answers its type.
    #[test]
    fn every_allocating_builtin_answers_its_return_type() {
        let rets: Vec<(&str, String)> = returns().map(|(n, t)| (n, t.to_string())).collect();
        let of = |n: &str| {
            rets.iter()
                .find(|(k, _)| *k == n)
                .map(|(_, t)| t.clone())
                .unwrap_or_else(|| panic!("`{n}` answers no return type"))
        };
        for (name, ty) in [
            ("toJson", "String"),
            ("jsonSchema", "String"),
            ("schemaOf", "Schema"),
            ("moduleInterface", "ModuleInterface"),
            ("moduleCode", "ModuleCode"),
            ("contractOf", "ContractInfo"),
        ] {
            assert_eq!(of(name), ty, "`{name}` answers the wrong type");
        }
        assert_eq!(of("fromJson"), "Validation<T>");
        // Held back by the module doc; giving one a row is a decision.
        for held in ["value", "@list"] {
            assert!(
                !rets.iter().any(|(k, _)| *k == held),
                "`{held}` is held back by the audit and may not answer for a call"
            );
        }
    }

    #[test]
    fn the_census_facts_are_on_the_signatures() {
        for (name, i) in [("@push", 1), ("close", 0)] {
            assert_eq!(
                capability(name, i),
                Some(Capability::Consume),
                "`{name}` argument {i} is taken for good"
            );
        }
        for name in ["@pop", "@swapRemove", "@remove"] {
            assert_eq!(capability(name, 0), Some(Capability::Modify));
        }
    }
}
