//! The program-level tables the ownership passes read: for a type, whether it
//! owns heap, how it is released and whether it must be used ([`Owned`]); for
//! a callee, its parameters' capabilities ([`ArgCaps`]). Each reads a
//! declaration. `None` means "do not release" and "does not move", so an
//! unnamed type leaks, which is safe.

use std::collections::HashMap;

use crate::ast::*;
use crate::own::{DropKind, Linear};
use crate::prelude::Role;
use crate::types::Decls;

/// The `Owned` protocol: how a type is released, answered only here. The
/// built-in rows are seeded, not read from `std/`, because a bare file has no
/// std; a program adds rows with `impl Owned for T`. `Default` is the seed
/// alone.
#[derive(Clone, Default)]
pub struct Owned {
    /// Type key to its flattened `release`, one per `impl Owned for T`.
    impls: HashMap<String, String>,
    /// Type keys with `impl MustUse for T`, each with whether it copies
    /// ([`Linear::copies`]).
    linear: HashMap<String, bool>,
    /// Shared with each [`Owned::as_written`] copy; fixed by [`Owned::new`].
    types: std::sync::Arc<HashMap<String, TypeDecl>>,
    /// Whether a type parameter answers as a String does ([`Owned::as_written`]).
    params_own: bool,
    /// The type keys whose `impl Owned` is generic, as `impl<T> Owned for Slots<T>` is.
    generic: std::collections::HashSet<String>,
}

/// What a binding of a type needs from its release: whether it owns heap,
/// the row that makes it linear, and its [`Owned::declared_releases`].
type NameFacts = (bool, Option<crate::own::Linear>, Vec<String>);

/// [`Owned::name_facts`] of one program's tables by type, indexed by
/// `params_own`. The caller owns it, so each thread that builds bodies keeps
/// its own.
pub type NameMemo = [HashMap<Type, NameFacts>; 2];

impl Owned {
    pub fn new(program: &Program) -> Self {
        let impls = program
            .impls
            .iter()
            .filter(|i| i.protocol == Role::Owned.name())
            // A generic head is keyed by its type constructor (`Slots`); each
            // drop site solves the instance from the binding's type.
            .filter_map(|i| crate::types::type_key(&i.ty))
            .map(|k| {
                let m =
                    crate::types::impl_method_name(Role::Owned.name(), &k, Role::Owned.member(0));
                (k.into_owned(), m)
            })
            .collect();
        Owned {
            impls,
            // Keyed by constructor, so `impl<T> MustUse for Pool<T>` obliges
            // every instance.
            linear: (program.impls.iter())
                .filter(|i| i.protocol == Role::MustUse.name())
                .filter_map(|i| Some(crate::types::type_key(&i.ty)?.into_owned()))
                .map(|k| {
                    let has = |p: Role| {
                        (program.impls.iter()).any(|i| {
                            i.protocol == p.name()
                                && crate::types::type_key(&i.ty).as_deref() == Some(k.as_str())
                        })
                    };
                    let copies = !has(Role::Owned) || has(Role::Copy);
                    (k, copies)
                })
                .collect(),
            types: std::sync::Arc::new(crate::types::decl_map(program)),
            params_own: false,
            generic: (program.impls.iter())
                .filter(|i| i.protocol == Role::Owned.name() && crate::types::mentions_param(&i.ty))
                .filter_map(|i| Some(crate::types::type_key(&i.ty)?.into_owned()))
                .collect(),
        }
    }

    /// Whether a value of `ty` may hold a type with a generic `impl Owned`, whose
    /// release is instantiated per type: false only where no part can. It reads
    /// the declarations in place and allocates nothing. A name already on the
    /// walk adds nothing; past sixteen nested names it answers true.
    pub fn may_hold_generic_release(&self, ty: &Type) -> bool {
        let generic = |t: &Type| match t {
            Type::Named(n) | Type::App(Head::Decl(n), _) => self.generic.contains(n.as_str()),
            _ => false,
        };
        !self.generic.is_empty() && self.may_hold(ty, &generic)
    }

    /// Whether a value of `ty` may hold a function value, as
    /// [`Owned::may_hold_generic_release`] reads the declarations.
    pub fn may_hold_function(&self, ty: &Type) -> bool {
        self.may_hold(ty, &|t| matches!(t, Type::Fn(..)))
    }

    /// Whether `is` answers true of `ty` or a part of it.
    fn may_hold(&self, ty: &Type, is: &dyn Fn(&Type) -> bool) -> bool {
        type Is<'i> = &'i dyn Fn(&Type) -> bool;
        fn go<'t>(o: &'t Owned, ty: &'t Type, is: Is, up: &mut [&'t str; 16], n_up: usize) -> bool {
            match ty {
                _ if is(ty) => true,
                Type::Named(n) | Type::App(Head::Decl(n), _) => {
                    if let Type::App(_, args) = ty {
                        if args
                            .iter()
                            .filter_map(Arg::ty)
                            .any(|a| go(o, a, is, up, n_up))
                        {
                            return true;
                        }
                    }
                    if up[..n_up].contains(&n.as_str()) {
                        return false;
                    }
                    let Some(d) = o.types.get(n.as_str()) else {
                        return false;
                    };
                    if n_up == up.len() {
                        return true;
                    }
                    up[n_up] = n;
                    go(o, &d.base, is, up, n_up + 1)
                }
                Type::App(Head::Intrinsic(_), _) => ty.children().any(|t| go(o, t, is, up, n_up)),
                Type::Record(fs) => fs.iter().any(|f| go(o, &f.ty, is, up, n_up)),
                Type::Enum(vs) => {
                    (vs.iter().flat_map(|v| &v.payload)).any(|t| go(o, t, is, up, n_up))
                }
                _ => false,
            }
        }
        go(self, ty, is, &mut [""; 16], 0)
    }

    /// Returns this table with every type parameter owning heap, for judging a
    /// generic body as written: it must hold at the worst instance, and no user
    /// bound can say that a type parameter owns no heap.
    pub fn as_written(&self) -> Self {
        Owned {
            params_own: true,
            ..self.clone()
        }
    }

    /// `ty` with every type parameter, and every application of a
    /// constructor parameter, read as `String` when `params_own` is set.
    fn standing<'t>(&self, ty: &'t Type) -> std::borrow::Cow<'t, Type> {
        if !self.params_own || !crate::types::mentions_param(ty) {
            return std::borrow::Cow::Borrowed(ty);
        }
        let mut owned = ty.clone();
        crate::types::walk_type_mut(&mut owned, &mut |t| {
            if matches!(t, Type::Param(_) | Type::App(Head::Param(_), _)) {
                *t = Type::string();
            }
        });
        std::borrow::Cow::Owned(owned)
    }

    /// Returns the row that gives `ty` a must-use obligation, if any: a linear
    /// type. A declared row wins; otherwise the resolved type answers, a
    /// built-in type by its home's impl ([`crate::prelude::BUILT_IN`]).
    pub fn linear_kind(&self, ty: &Type) -> Option<Linear> {
        self.linear_within(ty, None, false)
    }

    /// Whether `ty` holds a must-use value anywhere, a record's fields
    /// included: `drop` may release such a record, though it owes nothing.
    pub fn holds_must_use(&self, ty: &Type) -> bool {
        self.linear_within(ty, None, true).is_some()
    }

    /// [`Owned::linear_kind`] under the declared types `up` is walking, so a
    /// self-referring type ends where it refers back, and through record
    /// fields where `fields` holds. The walk allocates nothing a type that
    /// holds no obligation needs.
    fn linear_within(&self, ty: &Type, up: Option<&Walked<'_>>, fields: bool) -> Option<Linear> {
        let here;
        let up = match ty {
            Type::Named(n) | Type::App(Head::Decl(n), _) => {
                if let Some(&copies) = self.linear.get(n.as_str()) {
                    return Some(Linear {
                        by: n.to_string().into(),
                        copies,
                    });
                }
                if std::iter::successors(up, |w| w.up).any(|w| w.name == n.as_str()) {
                    return None;
                }
                here = Walked { name: n, up };
                Some(&here)
            }
            _ => up,
        };
        // A container answers what it holds, and its release releases that,
        // so `drop` discharges each part. A record answers only its own row: a
        // field never makes it must-use. A type parameter answers `None`, so a
        // generic body carries no obligation.
        let any = |ts: &mut dyn Iterator<Item = &Type>| {
            for t in ts {
                if let Some(l) = self.linear_within(t, up, fields) {
                    return Some(l);
                }
            }
            None
        };
        match &*crate::types::resolved(ty, &*self.types) {
            t @ Type::App(Head::Intrinsic(_), _)
                if crate::prelude::built_in(Role::MustUse.name(), t) =>
            {
                let by = crate::types::built_in_key(t)?.into();
                let copies = !crate::prelude::built_in(Role::Owned.name(), t)
                    || crate::prelude::built_in(Role::Copy.name(), t);
                Some(Linear { by, copies })
            }
            t @ Type::App(Head::Intrinsic(_), _) => any(&mut t.children()),
            Type::Record(fs) if fields => any(&mut fs.iter().map(|f| &f.ty)),
            Type::Enum(vs) => any(&mut vs.iter().flat_map(|v| &v.payload)),
            _ => None,
        }
    }

    /// Whether letting a value of `ty` go out of scope is an error.
    pub fn must_use(&self, ty: &Type) -> bool {
        self.linear_kind(ty).is_some()
    }

    /// The program's type declarations. Use this rather than calling
    /// [`crate::types::decl_map`], which clones them all, per node.
    pub fn types(&self) -> &HashMap<String, TypeDecl> {
        &self.types
    }

    /// [`Owned::owns_heap`], [`Owned::linear_kind`] and
    /// [`Owned::declared_releases`] of `ty`, each walk made once per type and
    /// `memo`. `memo` serves this program's tables only.
    pub fn name_facts(&self, ty: &Type, memo: &mut NameMemo) -> NameFacts {
        let memo = &mut memo[usize::from(self.params_own)];
        if let Some(f) = memo.get(ty) {
            return f.clone();
        }
        let f = (
            self.owns_heap(ty),
            self.linear_kind(ty),
            self.declared_releases(ty),
        );
        memo.insert(ty.clone(), f.clone());
        f
    }

    /// Whether `ty` transitively owns heap. Differs from
    /// [`Owned::release_kind`] being `Some` where a type owns heap but has no
    /// release row, such as a `Stream`.
    pub fn owns_heap(&self, ty: &Type) -> bool {
        owns_heap_as(ty, &*self.types, self.params_own)
    }

    /// Whether `name` is a declared `release` body.
    pub fn is_release_fn(&self, name: &str) -> bool {
        self.impls.values().any(|f| f == name)
    }

    /// Returns the declared `release` bodies a release of `ty` may call, sorted:
    /// the row of every type the release walk reaches, which stops at a row. A
    /// function value, a lazy value or a stream may hold a value of any type, so
    /// each answers every row.
    pub fn declared_releases(&self, ty: &Type) -> Vec<String> {
        let (mut out, values) = self.releases_apart(ty);
        if !values.is_empty() {
            out.extend(self.impls.values().cloned());
            out.sort();
            out.dedup();
        }
        out
    }

    /// Returns the declared `release` bodies a release of `ty` may call outside
    /// its function values, sorted, and the type of each function value it
    /// releases, whose captures say what that release calls.
    pub fn releases_apart(&self, ty: &Type) -> (Vec<String>, Vec<Type>) {
        type Found = (Vec<String>, Vec<Type>);
        fn go(o: &Owned, ty: &Type, seen: &mut Vec<String>, out: &mut Found) {
            if let Some(f) = crate::types::type_key(ty).and_then(|k| o.impls.get(&*k)) {
                out.0.push(f.clone());
                return;
            }
            if let Type::Named(n) | Type::App(Head::Decl(n), _) = ty {
                if !seen.iter().any(|s| n == s) && o.types.contains_key(n.as_str()) {
                    seen.push(n.to_string());
                    go(o, &crate::types::resolved(ty, &*o.types), seen, out);
                }
                return;
            }
            match ty {
                Type::Fn(..) if !out.1.contains(ty) => out.1.push(ty.clone()),
                Type::Lazy(_) | Type::App(Head::Intrinsic(Intrinsic::Stream), _) => {
                    out.0.extend(o.impls.values().cloned())
                }
                Type::App(Head::Intrinsic(_), _) => ty.children().for_each(|t| go(o, t, seen, out)),
                Type::Record(fs) => fs.iter().for_each(|f| go(o, &f.ty, seen, out)),
                Type::Enum(vs) => vs
                    .iter()
                    .flat_map(|v| &v.payload)
                    .for_each(|p| go(o, p, seen, out)),
                _ => {}
            }
        }
        let mut out = Found::default();
        if !self.impls.is_empty() {
            go(self, ty, &mut Vec::new(), &mut out);
        }
        out.0.sort();
        out.0.dedup();
        out
    }

    /// Returns `ty` when it declares its release in a module other than
    /// `module`: a body of `module` cannot take a value of it apart.
    pub fn released_elsewhere(&self, ty: &Type, module: Option<&str>) -> Option<Type> {
        let k = self.declares_release(ty)?;
        let home = self.types.get(k).map(|d| d.module.as_deref());
        (home != Some(module)).then(|| ty.clone())
    }

    /// Returns the key of `ty` when it declares its release by `impl Owned`.
    /// It allocates nothing, so a walk may ask it of every part.
    pub fn declares_release<'t>(&self, ty: &'t Type) -> Option<&'t str> {
        let (Type::Named(k) | Type::App(Head::Decl(k), _)) = ty else {
            return None;
        };
        self.impls.contains_key(k.as_str()).then_some(k.as_str())
    }

    /// Returns the declared `release` row of `ty`, which [`Owned::release_kind`]
    /// tries first. It resolves nothing, so its cost does not grow with `ty`.
    fn declared_release(&self, ty: &Type) -> Option<DropKind> {
        let f = crate::types::type_key(ty).and_then(|k| self.impls.get(&*k))?;
        Some(DropKind::Release(f.clone(), ty.clone()))
    }

    /// Returns how a value of `ty` is reclaimed, or `None` when it owns no heap.
    /// A declared row wins; otherwise the resolved type answers. A type that
    /// reaches itself answers `Deep` as any aggregate does: the emitter writes
    /// one walk per type, and the walk of a part on the cycle calls it again.
    /// The match has no `_` arm, so a new [`Type`] variant must decide.
    pub fn release_kind(&self, ty: &Type) -> Option<DropKind> {
        self.kind_within(&self.standing(ty), None)
    }

    /// [`Owned::release_kind`] under the names `up` is resolving: a name met
    /// again is an array of itself, which owns heap, so it answers `Deep`.
    fn kind_within(&self, ty: &Type, up: Option<&Walked<'_>>) -> Option<DropKind> {
        if let Some(r) = self.declared_release(ty) {
            return Some(r);
        }
        let here;
        let up = match ty {
            Type::Named(n) | Type::App(Head::Decl(n), _) => {
                if std::iter::successors(up, |w| w.up).any(|w| w.name == n.as_str()) {
                    return Some(DropKind::Deep(ty.clone()));
                }
                here = Walked { name: n, up };
                Some(&here)
            }
            _ => up,
        };
        let part = |e: &Type| self.kind_within(e, up).is_some();
        let kind = match crate::types::represented(ty, &*self.types).into_owned() {
            // An array owns its elements (every route into one is a store), so
            // an element with a row makes it `Deep`, the release walk. A
            // `Param` element is `Deep` too: the emitters substitute the
            // instance before walking.
            t if t.array_of().is_some() => {
                let e = t.array_of().expect("an array");
                let param = matches!(
                    &*crate::types::resolved(e, &*self.types),
                    Type::Param(_) | Type::App(Head::Param(_), _)
                );
                Some(if part(e) || param {
                    DropKind::Deep(t)
                } else {
                    DropKind::FreeArr
                })
            }
            // The same recursion over a `SmallArray`'s slots and a `Map`'s keys
            // and values.
            t @ Type::App(Head::Intrinsic(Intrinsic::SmallArray), _) => {
                Some(if t.children().any(|e| part(e)) {
                    DropKind::Deep(t)
                } else {
                    DropKind::FreeSmallArr
                })
            }
            t if t.map_of().is_some() => {
                let (k, v) = t.map_of().expect("a map");
                let deep = part(k) || part(v);
                Some(if deep {
                    DropKind::Deep(t)
                } else {
                    DropKind::FreeMap
                })
            }
            // A stream's `Owned` release is intrinsic: it closes the stream.
            Type::App(Head::Intrinsic(Intrinsic::Stream), _) => Some(DropKind::CloseStream),
            Type::Int
            | Type::IntN { .. }
            | Type::Float
            | Type::Float32
            | Type::Bool
            | Type::Unit
            | Type::Literal(_)
            | Type::Union(_)
            | Type::Logger
            | Type::Never
            | Type::Err => None,
            // A function value's capture block is one allocation, and its
            // release walks the captures the tag names (`lower_fnval_free`).
            t @ Type::Fn(..) => Some(DropKind::Deep(t)),
            // An aggregate owns its places (a store into one is a move), so
            // releasing it releases them. `Option` and `Result` resolve to
            // enums and take this arm.
            t @ (Type::Record(_) | Type::Enum(_) | Type::App(Head::Intrinsic(_), _)) => {
                owns_heap(&t, &*self.types).then_some(DropKind::Deep(t))
            }
            // `resolve` answers `lazy T` as `fn() -> T`; this is its
            // depth-limited fallback.
            Type::Lazy(_) => None,
            // Not runtime values: an operator resolves to its base, a `Param` is
            // erased by monomorphization, and an undeclared name owns nothing
            // (`Code` is a handle; see [`owns_heap`]).
            Type::Omit(..)
            | Type::Pick(..)
            | Type::Merge(..)
            | Type::Partial(_)
            | Type::Param(_)
            | Type::Elem(_)
            | Type::Order(_)
            | Type::Named(_)
            | Type::App(Head::Decl(_) | Head::Param(_), _) => None,
        };
        kind
    }
}

/// Returns the name of a type `ty` reaches from itself, if any. A structural
/// walk such as `copy` has no bottom there, so a caller refuses the type by name
/// instead of overflowing the stack; the type declares its own `Copy`.
pub fn self_referring(ty: &Type, types: &dyn Decls) -> Option<String> {
    fn go(ty: &Type, types: &dyn Decls, seen: &mut Vec<String>) -> Option<String> {
        if let Type::Named(n) | Type::App(Head::Decl(n), _) = ty {
            if seen.iter().any(|s| s == n) {
                return Some(n.to_string());
            }
            if types.decl(n).is_none() {
                return None;
            }
            // A name that resolves to itself (`String`) is a leaf.
            let resolved = crate::types::resolved(ty, types);
            if *resolved == *ty {
                return None;
            }
            seen.push(n.to_string());
            let r = go(&resolved, types, seen);
            seen.pop();
            return r;
        }
        let mut deeper = |t: &Type| go(t, types, seen);
        match ty {
            Type::App(Head::Intrinsic(_), _) => ty.children().find_map(deeper),
            Type::Lazy(t) => deeper(t),
            Type::Record(fs) => fs.iter().find_map(|f| go(&f.ty, types, seen)),
            Type::Enum(vs) => vs
                .iter()
                .find_map(|v| v.payload.iter().find_map(|p| go(p, types, seen))),
            _ => None,
        }
    }
    go(ty, types, &mut Vec::new())
}

/// Whether a value of `ty` transitively owns heap or a value whose type says
/// how it is released, so it moves rather than copies and its end releases it.
pub fn owns_heap(ty: &Type, types: &dyn Decls) -> bool {
    owns_heap_as(ty, types, false)
}

/// [`owns_heap`], with each type parameter owning heap where `params_own`,
/// as the `String` [`Owned::standing`] puts in its place would.
fn owns_heap_as(ty: &Type, types: &dyn Decls, params_own: bool) -> bool {
    fn go(ty: &Type, types: &dyn Decls, seen: &mut Vec<String>, params_own: bool) -> bool {
        // A name that reaches itself owns heap: the recursive field must be
        // boxed. A depth limit here answered `false` for `type Tree` and leaked
        // every tree's boxes; do not bring one back.
        // `String` names no declaration a program holds and owns its block.
        if let (Type::Named(n) | Type::App(Head::Decl(n), _), false) = (ty, ty.is_string()) {
            if seen.iter().any(|x| x == n) {
                return true;
            }
            // An undeclared name owns nothing. `Code` is such a name: a handle
            // into the generator's piece arena, with nothing guest-side to free.
            let Some(d) = types.decl(n) else {
                return false;
            };
            // What its `release` ends counts as heap: a file, a socket or a C
            // handle in a number.
            if d.released {
                return true;
            }
            seen.push(n.to_string());
            let r = go(&crate::types::resolved(ty, types), types, seen, params_own);
            seen.pop();
            return r;
        }
        // `go` pops what it pushes, so the children share one `seen`.
        let mut deeper = |t: &Type| go(t, types, seen, params_own);
        match &*crate::types::represented(ty, types) {
            Type::App(Head::Intrinsic(Intrinsic::Array), _)
            | Type::App(Head::Intrinsic(Intrinsic::SmallArray), _)
            | Type::App(Head::Intrinsic(Intrinsic::Map), _)
            | Type::App(Head::Intrinsic(Intrinsic::Stream), _)
            | Type::App(Head::Intrinsic(Intrinsic::Task), _) => true,
            t @ Type::App(Head::Intrinsic(_), _) => t.children().any(deeper),
            Type::Lazy(t) => deeper(t),
            Type::Record(fs) => fs.iter().any(|f| deeper(&f.ty)),
            // A boxed payload owns its box; `layout::payload_boxed` is the
            // layout's rule.
            Type::Enum(vs) => vs.iter().any(|v| {
                v.payload
                    .iter()
                    .any(|t| crate::layout::payload_boxed(t, types) || deeper(t))
            }),
            // A function value's capture block is heap, so a `fn` moves; if it
            // copied freely the block would be released twice. Its copy is
            // `@__vyrn_fnval_copy`, a switch on the tag's block size.
            Type::Fn(..) => true,
            Type::Param(_) | Type::App(Head::Param(_), _) => params_own,
            _ => false,
        }
    }
    go(ty, types, &mut Vec::new(), params_own)
}

/// Whether the release walk of `ty` can skip every one of `paths` (the holes
/// a `consume` left) in a body of `module`. A path is a chain of record fields
/// and enum payloads spelled `Variant.i`. A path that names no part answers
/// false, and so does a type on the chain that declares its release in another
/// module ([`hole_walk`]). The walk is structural under a type `module`
/// declares: the module that declares a type takes it apart.
pub fn skippable(proto: &Owned, ty: &Type, paths: &[String], module: Option<&str>) -> bool {
    paths
        .iter()
        .all(|p| hole_walk(proto, ty, p, module) == Ok(()))
}

/// Walks the hole `path` under `ty` for a body of `module`: `Ok` where the
/// release walk skips it, `Err(Some(t))` at the first type `t` on the chain
/// that declares its release in another module, which a body of `module` may
/// not take apart, and `Err(None)` where `path` names no part.
pub fn hole_walk(
    proto: &Owned,
    ty: &Type,
    path: &str,
    module: Option<&str>,
) -> Result<(), Option<Type>> {
    let mut cur = std::borrow::Cow::Borrowed(ty);
    let mut segs = path.split('.').filter(|s| !s.is_empty());
    while let Some(seg) = segs.next() {
        if let Some(t) = proto.released_elsewhere(&cur, module) {
            return Err(Some(t));
        }
        let next = match &*crate::types::resolved(&cur, &*proto.types) {
            Type::Record(fields) => fields.iter().find(|f| f.name == seg).map(|f| f.ty.clone()),
            Type::Enum(vs) => segs.next().and_then(|i| {
                let v = vs.iter().find(|v| v.name == seg)?;
                v.payload.get(i.parse::<usize>().ok()?).cloned()
            }),
            _ => None,
        };
        cur = std::borrow::Cow::Owned(next.ok_or(None)?);
    }
    Ok(())
}

/// Returns the holes inside field `name`, with its hop removed: `head.err`
/// becomes `err`, and a sibling's hole is dropped.
pub fn holes_under(holes: &[String], name: &str) -> Vec<String> {
    holes
        .iter()
        .filter_map(|h| h.strip_prefix(name)?.strip_prefix('.'))
        .map(str::to_string)
        .collect()
}

/// Whose capability row answers a call: the callee as the core resolved it,
/// before dispatch.
#[derive(Clone, Copy, Debug)]
pub enum CapsOf {
    /// A function the program declares.
    Fn(FnId),
    /// A protocol member, receiver first, as a caller reads it before
    /// dispatch (`MethodSig::recv`).
    Method(MethodId),
    /// A seeded builtin's row ([`crate::prelude::signature`]).
    Builtin(&'static Function),
    /// An `intrinsic fn`, by its index in [`Program::intrinsics`].
    Intrinsic(usize),
    /// No row: a call through a value, a constructor, a reserved name.
    None,
}

/// Every callee's parameter capabilities, keyed by the resolved callee.
/// `movecheck::arg_verdict` and the core both read it. It reads only
/// declarations, so one table serves every body.
#[derive(Clone, Default)]
pub struct ArgCaps {
    /// Every row's capabilities, end to end.
    caps: Vec<Capability>,
    /// Row `r` is `caps[ends[r - 1]..ends[r]]`, row 0 from 0: each function
    /// by [`FnId`], then each intrinsic by its index in
    /// [`Program::intrinsics`], then each protocol member.
    ends: Vec<u32>,
    /// The first intrinsic's row.
    intrinsics: usize,
    /// Each protocol's first row.
    protocols: Vec<u32>,
    /// Every function's and intrinsic's name, end to end.
    text: String,
    /// Each name's span in `text` and its callee, sorted by name, one per
    /// name: the first function under it, else the intrinsic. A protocol
    /// member is not here: the core names the member it resolved.
    names: Vec<(u32, u32, CapsOf)>,
}

impl ArgCaps {
    pub fn new(program: &Program) -> ArgCaps {
        let mut t = ArgCaps {
            intrinsics: program.functions.len(),
            ..ArgCaps::default()
        };
        let intrinsics = program.intrinsics().iter().enumerate();
        let callees = (program.functions.iter().enumerate())
            .map(|(i, f)| (f, CapsOf::Fn(FnId::nth(i))))
            .chain(intrinsics.map(|(i, f)| (f, CapsOf::Intrinsic(i))));
        for (f, of) in callees {
            t.row(f.params.iter().map(|p| p.capability));
            let start = t.text.len() as u32;
            t.text.push_str(&f.name);
            t.names.push((start, t.text.len() as u32, of));
        }
        for p in &program.protocols {
            t.protocols.push(t.ends.len() as u32);
            for m in &p.methods {
                t.row(m.caps().into_iter());
            }
        }
        let (text, mut names) = (&t.text, std::mem::take(&mut t.names));
        let name = |&(s, e, _): &(u32, u32, CapsOf)| &text[s as usize..e as usize];
        // Stable, so the first function under a name stays first.
        names.sort_by(|a, b| name(a).cmp(name(b)));
        names.dedup_by(|b, a| name(a) == name(b));
        t.names = names;
        t
    }

    fn row(&mut self, caps: impl Iterator<Item = Capability>) {
        self.caps.extend(caps);
        self.ends.push(self.caps.len() as u32);
    }

    /// Resolves a call site's name once: a function the program declares,
    /// else a seeded builtin.
    pub fn named(&self, name: &str) -> CapsOf {
        let at = |&(s, e, _): &(u32, u32, CapsOf)| &self.text[s as usize..e as usize];
        match self.names.binary_search_by(|n| at(n).cmp(name)) {
            Ok(i) => self.names[i].2,
            Err(_) => crate::prelude::signature(name).map_or(CapsOf::None, CapsOf::Builtin),
        }
    }

    /// The capability of position `ix` of a call to `of`. `None` is
    /// [`crate::movecheck::ArgVerdict::Unknown`], which frees nothing.
    pub fn at(&self, of: CapsOf, ix: usize) -> Option<Capability> {
        let row = match of {
            CapsOf::Fn(id) => id.index(),
            CapsOf::Intrinsic(i) => self.intrinsics + i,
            // A prelude protocol's member past the program's protocols
            // (`ast::MethodId`) is read from its static declaration.
            CapsOf::Method(m) => match self.protocols.get(m.protocol as usize) {
                Some(&first) => first as usize + m.member as usize,
                None => {
                    let p = crate::prelude::protocol(m.protocol as usize - self.protocols.len());
                    let sig = &p.methods[m.member as usize];
                    return match (&sig.recv, ix) {
                        (Some(r), 0) => Some(r.cap),
                        (Some(_), i) => sig.param_caps.get(i - 1).copied(),
                        (None, i) => sig.param_caps.get(i).copied(),
                    };
                }
            },
            CapsOf::Builtin(f) => return f.params.get(ix).map(|p| p.capability),
            CapsOf::None => return None,
        };
        let start = row.checked_sub(1).map_or(0, |r| self.ends[r] as usize);
        self.caps[start..self.ends[row] as usize].get(ix).copied()
    }
}

/// One declared type [`Owned::linear_kind`] is inside, and the ones around it.
struct Walked<'a> {
    name: &'a str,
    up: Option<&'a Walked<'a>>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{lexer::lex, parser::parse};

    /// The obligation comes out of the program: nothing in the compiler knows
    /// `Txn`.
    #[test]
    fn a_user_type_declares_that_it_must_be_used() {
        let src = "protocol MustUse {} \
                   type Txn = { id: Int64 } \
                   impl MustUse for Txn {} \
                   type Plain = { id: Int64 } \
                   fn main() -> Int64 { return 0 }";
        let p = parse(lex(src).unwrap()).unwrap();
        let owned = Owned::new(&p);
        let txn = Type::Named("Txn".into());
        assert_eq!(
            owned.linear_kind(&txn),
            Some(Linear {
                by: "Txn".into(),
                copies: true
            })
        );
        assert_eq!(owned.linear_kind(&Type::Named("Plain".into())), None);
        // A container answers with the row of the type that declared it.
        assert_eq!(
            owned.linear_kind(&Type::array(txn.clone())),
            Some(Linear {
                by: "Txn".into(),
                copies: true
            })
        );
        assert_eq!(
            owned.linear_kind(&Type::option(Type::map(Type::string(), txn))),
            Some(Linear {
                by: "Txn".into(),
                copies: true
            })
        );
        assert_eq!(
            owned.linear_kind(&Type::array(Type::Named("Plain".into()))),
            None
        );
        assert_eq!(
            owned.linear_kind(&Type::array(Type::Param("T".into()))),
            None
        );
        // A built-in type's row is its home's impl, which needs no declarations.
        assert_eq!(
            Owned::default().linear_kind(&Type::stream(Type::Int)),
            Some(Linear {
                by: "Stream".into(),
                copies: false
            })
        );
    }

    /// A record field and an enum payload are holders like an array: each
    /// passes its part's obligation on, a self-referring one included.
    #[test]
    fn an_enum_holding_a_must_use_value_is_must_use_and_a_record_is_not() {
        let src = "protocol MustUse {} \
                   type Txn = { id: Int64 } \
                   impl MustUse for Txn {} \
                   type Pool = { n: Int64, xs: Array<Txn> } \
                   type Empty = {} type Full = { value: Txn } type Slot = Empty | Full \
                   type Node = { t: Txn, next: Option<Node> } \
                   type Plain = { n: Int64, next: Option<Plain> } \
                   fn main() -> Int64 { return 0 }";
        let p = parse(lex(src).unwrap()).unwrap();
        let owned = Owned::new(&p);
        let txn = Some(Linear {
            by: "Txn".into(),
            copies: true,
        });
        assert_eq!(owned.linear_kind(&Type::Named("Slot".into())), txn);
        for t in ["Pool", "Node", "Plain"] {
            assert_eq!(owned.linear_kind(&Type::Named(t.into())), None, "{t}");
        }
    }

    /// A depth bound in `owns_heap` would bring back a silent leak of every
    /// recursive enum's boxes.
    #[test]
    fn a_self_referring_type_owns_heap() {
        use crate::ast::{EnumVariant, TypeDecl};
        let mut types: HashMap<String, TypeDecl> = HashMap::new();
        types.insert(
            "Tree".to_string(),
            TypeDecl {
                proved: false,
                type_bounds: Default::default(),
                written: None,
                sum: None,
                released: false,
                name: "Tree".to_string(),
                base: Type::Enum(vec![
                    EnumVariant {
                        name: "Leaf".to_string(),
                        payload: vec![],
                    },
                    EnumVariant {
                        name: "Node".to_string(),
                        payload: vec![Type::Named("Tree".into()), Type::Named("Tree".into())],
                    },
                ]),
                exported: false,
                export_to: Vec::new(),
                module: None,
                doc: None,
                type_params: vec![],
                predicate: None,
                private_fields: Default::default(),
                members: Vec::new(),
                annotations: Vec::new(),
                member_docs: Vec::new(),
                measure: None,
                line: 1,
            },
        );
        assert!(
            owns_heap(&Type::Named("Tree".into()), &types),
            "a recursive enum owns the boxes its payloads travel in"
        );
        assert!(
            !owns_heap(&Type::Int, &types),
            "an integer owns nothing, and the cycle rule must not change that"
        );
    }
}
