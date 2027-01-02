//! Type facts shared by the checker, the ownership passes and the backends:
//! structural resolution ([`resolve`], which erases `Omit`/`Pick`/`Merge`),
//! assignability, the protocol names the compiler knows and their impl
//! lookups, `where`-predicate reflection (`schemaOf`, `jsonSchema`), and the
//! monomorphization bounds.

use std::borrow::Cow;
use std::collections::HashMap;

use crate::ast::*;
use crate::codec::Wire;
use crate::prim::Cmp;

/// Returns the structural identity of a value's `Debug` form: 64 bits of
/// SHA-256, as hex. Every synthesizer that names a function after a type
/// appends it, because the readable spelling (`mangle_ty`) is not injective
/// and the name is also the worklist's dedup key. `Debug` over [`Type`] is a
/// total, injective rendering; it is not a stable format, so no artifact
/// outside the emitted module may carry a key, and `struct_key_is_pinned` pins
/// a table. A 64-bit collision is detected: the `TypeArg` builder keeps the
/// type beside the key.
pub fn struct_key(x: &impl std::fmt::Debug) -> String {
    crate::hash::sha256_hex(format!("{x:?}").as_bytes())[..16].to_string()
}

/// Bounds resolution of a cyclic alias (`type A = Omit<A, x>`). Deeper than
/// this yields `Unit`, a type error downstream rather than a stack overflow.
const MAX_DEPTH: usize = 64;

/// The target type of a numeric conversion `Name(x)` such as `Int32(x)`, or
/// `None` if `name` is not a numeric type name.
pub fn numeric_conv_target(name: &str) -> Option<Type> {
    match name {
        "Int64" => Some(Type::Int),
        "Int32" => Some(Type::IntN {
            bits: 32,
            signed: true,
        }),
        "Int16" => Some(Type::IntN {
            bits: 16,
            signed: true,
        }),
        "Int8" => Some(Type::IntN {
            bits: 8,
            signed: true,
        }),
        "UInt8" => Some(Type::IntN {
            bits: 8,
            signed: false,
        }),
        "UInt16" => Some(Type::IntN {
            bits: 16,
            signed: false,
        }),
        "UInt32" => Some(Type::IntN {
            bits: 32,
            signed: false,
        }),
        "UInt64" => Some(Type::IntN {
            bits: 64,
            signed: false,
        }),
        "Float64" => Some(Type::Float),
        "Float32" => Some(Type::Float32),
        _ => None,
    }
}

/// The internal names of a conversion to `Int<N>` and to `UInt<N>`.
const SIZED: [&str; 2] = ["@int", "@uint"];

/// Whether `name` takes a size and then names an integer: `Int<N>`.
pub fn is_sized(name: &str) -> bool {
    matches!(name, "Int" | "UInt")
}

/// The call `Int<n>(x)` or `UInt<n>(x)` makes: `Int8(x)` at a size the machine
/// has, and else an internal name with the size as its argument.
pub fn sized_name(name: &str, args: &[Arg]) -> Option<(String, Vec<Arg>)> {
    let ("Int" | "UInt", [Arg::Const(n)]) = (name, args) else {
        return None;
    };
    let ty = Type::sized(name == "Int", n.clone());
    Some(match ty.open_int() {
        Some(signed) => (SIZED[usize::from(!signed)].to_string(), args.to_vec()),
        None => (ty.to_string(), Vec::new()),
    })
}

/// The type the call `name` with the size `args` converts to, where
/// [`sized_name`] gave the name.
pub fn sized_call(name: &str, args: &[Arg]) -> Option<Type> {
    let at = SIZED.iter().position(|s| *s == name)?;
    Some(Type::sized(at == 0, args.first()?.norm()?.clone()))
}

/// Whether [`sized_name`] gave `name`.
pub fn converts_open(name: &str) -> bool {
    SIZED.contains(&name)
}

/// `Int32`.
pub const INT32: Type = Type::IntN {
    bits: 32,
    signed: true,
};

/// The key a type has as a protocol-impl target, or `None` for a structural
/// type. A generic type keys on its constructor alone, so one impl serves every
/// instance and two impls for one constructor collide. A tuple keys on how many
/// parts it has; only an implied impl ([`crate::implied`]) is for one.
pub fn type_key(ty: &Type) -> Option<std::borrow::Cow<'_, str>> {
    use std::borrow::Cow::Borrowed;
    match ty {
        Type::Bool => Some(Borrowed("Bool")),
        Type::Named(n) | Type::App(Head::Decl(n), _) => Some(Borrowed(n)),
        t if t.is_numeric() => built_in_key(t).map(Borrowed),
        Type::Enum(vs) => crate::sums::of_variants(vs).map(|s| s.name.into()),
        Type::App(Head::Intrinsic(k), _) if k.keys_impls() => Some(Borrowed(k.key())),
        // No declaration's name starts with a parenthesis.
        Type::Record(fs) if crate::ast::positional(fs) => Some(format!("({})", fs.len()).into()),
        _ => None,
    }
}

/// The key that names the functions an `impl` of `ty` declares (`Array.push`,
/// `BoundedArray.push`): an inline array's own, where [`home_key`] gives the
/// home's.
pub fn owner_key(ty: &Type) -> Option<Cow<'static, str>> {
    match ty {
        Type::App(Head::Intrinsic(k @ (Intrinsic::ArrayN | Intrinsic::BoundedArray)), _) => {
            Some(Cow::Borrowed(k.key()))
        }
        t => home_key(t),
    }
}

/// The key a type's home is found by ([`crate::prelude::TYPE_HOMES`]): its
/// [`type_key`], or the name of a vector or mask,
/// `Stream`, `Array` or `Map`, which no impl keys on.
pub fn home_key(ty: &Type) -> Option<std::borrow::Cow<'static, str>> {
    match built_in_key(ty) {
        Some(k) => Some(k.into()),
        None => type_key(ty).map(|k| k.into_owned().into()),
    }
}

/// The part `x.length` reads in a clause over a value of `ty`: `length` on a
/// type `std/types/builtins` implements `Length` for, the declaration's
/// [`TypeDecl::measure`] on a user type. `None` where no `Length` answers.
pub fn length_part<'d>(ty: &Type, decls: &'d dyn Decls) -> Option<&'d str> {
    let length = crate::prelude::Role::Length;
    if let Type::Named(n) | Type::App(Head::Decl(n), _) = ty {
        if let Some(m) = decls.decl(n).and_then(|d| d.measure.as_deref()) {
            return Some(m);
        }
    }
    crate::prelude::built_in(length.name(), &resolved(ty, decls)).then_some(length.member(0))
}

/// The [`home_key`] of a built-in type, without allocating.
pub fn built_in_key(ty: &Type) -> Option<&'static str> {
    Some(match ty {
        Type::App(Head::Intrinsic(Intrinsic::Array), _)
        | Type::App(Head::Intrinsic(Intrinsic::ArrayN | Intrinsic::BoundedArray), _) => "Array",
        Type::App(Head::Intrinsic(Intrinsic::Map), _) => "Map",
        t if t.is_string() => crate::ast::STRING,
        Type::Bool => "Bool",
        Type::Int => "Int64",
        Type::Float => "Float64",
        Type::Float32 => "Float32",
        Type::App(Head::Intrinsic(k @ (Intrinsic::Simd | Intrinsic::SimdMask)), _) => k.key(),
        Type::App(Head::Intrinsic(k @ (Intrinsic::Int | Intrinsic::UInt)), _) => k.key(),
        Type::App(Head::Intrinsic(Intrinsic::Stream), _) => "Stream",
        Type::App(Head::Intrinsic(Intrinsic::Task), _) => "Task",
        Type::Enum(vs) => return crate::sums::of_variants(vs).map(|s| s.name),
        Type::IntN { bits, signed } => match (bits, signed) {
            (8, true) => "Int8",
            (16, true) => "Int16",
            (32, true) => "Int32",
            (64, true) => "Int64",
            (8, false) => "UInt8",
            (16, false) => "UInt16",
            (32, false) => "UInt32",
            (64, false) => "UInt64",
            _ => return None,
        },
        _ => return None,
    })
}

/// The keys of the types an impl for `ty` serves: its [`type_key`], and for
/// `Int<N>` or `UInt<N>` each size's too.
pub fn served_keys(ty: &Type) -> impl Iterator<Item = Cow<'_, str>> {
    let sizes: &[&str] = match ty.open_int() {
        Some(true) => &["Int8", "Int16", "Int32", "Int64"],
        Some(false) => &["UInt8", "UInt16", "UInt32", "UInt64"],
        None => &[],
    };
    (type_key(ty).into_iter()).chain(sizes.iter().map(|k| Cow::Borrowed(*k)))
}

/// Whether `ty` is the number type `want`, or one of its sizes where `want` is
/// `Int<N>` or `UInt<N>`.
pub fn admits(want: &Type, ty: &Type) -> bool {
    match want.open_int() {
        Some(signed) => ty.int_size().is_some_and(|(s, _)| s == signed),
        None => want == ty,
    }
}

/// Whether an impl for the built-in type `ty` is one for the type keyed `key`.
pub fn serves(ty: &Type, key: &str) -> bool {
    built_in_key(ty) == Some(key) || served_keys(ty).skip(1).any(|k| k == key)
}

/// The flattened name of an `impl` method, e.g. `Show$Int64$toString`. `$` is no
/// identifier character, so no source spells one. A type key may hold `$`
/// (`Copy$json$Json$copy`); a protocol or method name never does, so the first
/// and the last `$` delimit the key.
pub fn impl_method_name(protocol: &str, type_key: &str, method: &str) -> String {
    debug_assert!(
        !protocol.contains('$') && !method.contains('$'),
        "`impl {protocol}` method `{method}` holds the flattening separator"
    );
    format!("{protocol}${type_key}${method}")
}

/// [`impl_method_name`] of a member that also takes an operand keyed `by`
/// ([`ImplBlock::selector`]), in one allocation.
pub fn member_name(protocol: &str, type_key: &str, by: Option<&str>, method: &str) -> String {
    match by {
        Some(by) => format!("{protocol}${type_key}{}{by}${method}", crate::ast::BY),
        None => impl_method_name(protocol, type_key, method),
    }
}

/// The type key of the `protocol` method `method` that `name` flattens, with
/// its operand's where the name holds one ([`ImplBlock::selector`]), or `None`
/// for any other name.
pub fn impl_method_key<'a>(name: &'a str, protocol: &str, method: &str) -> Option<&'a str> {
    let rest = name.strip_prefix(protocol)?.strip_prefix('$')?;
    rest.strip_suffix(method)?.strip_suffix('$')
}

/// A program's impl blocks in source order, with the one index that answers
/// which impls a type key has. The index is built on the first lookup and
/// dropped on every mutable access, so a lookup never reads another list's.
#[derive(Clone, Default)]
pub struct Impls {
    blocks: Vec<ImplBlock>,
    /// Type key to the positions of its impls in `blocks`, ascending.
    by_key: std::sync::OnceLock<HashMap<String, Vec<usize>>>,
}

impl Impls {
    /// Returns the impls that serve `ty`, in source order ([`ImplBlock::covers`]).
    /// Every question about a type's impls asks this.
    pub fn of<'s, 'q>(
        &'s self,
        ty: &'q Type,
        decls: &'q dyn Decls,
    ) -> impl Iterator<Item = &'s ImplBlock> + use<'s, 'q> {
        (type_key(ty).into_iter())
            .flat_map(|k| self.of_key(&k))
            .filter(move |i| i.covers(ty, decls))
    }

    /// Returns the impls of the type constructor keyed `key`, in source order, each at
    /// whatever arguments its head writes. A value's impl is one of [`Impls::of`].
    pub fn of_key(&self, key: &str) -> impl Iterator<Item = &ImplBlock> {
        let by_key = self.by_key.get_or_init(|| {
            let mut by_key: HashMap<String, Vec<usize>> = HashMap::new();
            for (i, b) in self.blocks.iter().enumerate() {
                for k in served_keys(&b.ty) {
                    by_key.entry(k.into_owned()).or_default().push(i);
                }
            }
            by_key
        });
        (by_key.get(key).into_iter().flatten()).map(|&i| &self.blocks[i])
    }

    /// Whether the constructor keyed `key` has an `impl protocol` at any arguments.
    pub fn declares(&self, protocol: &str, key: &str) -> bool {
        self.of_key(key).any(|i| i.protocol == protocol)
    }

    /// Returns the first `impl protocol` that serves `ty`.
    pub fn get(&self, protocol: &str, ty: &Type, decls: &dyn Decls) -> Option<&ImplBlock> {
        self.of(ty, decls).find(|i| i.protocol == protocol)
    }

    /// The type a `ty` is read as where the member `name` is called on it, of `via` where
    /// a bound names the protocol: `ty` if an impl of its own has the member, or else its
    /// base, which is what a bound accepts a refinement or an alias by, or else the one
    /// union that lists the record `ty` and has the member ([`one_union`]).
    /// [`Impls::answering`] picks among the impls of that type.
    pub fn read_as<'t>(
        &self,
        ty: &'t Type,
        decls: &'t dyn Decls,
        name: &str,
        via: Option<&str>,
    ) -> Option<Cow<'t, Type>> {
        let has = |i: &&ImplBlock| {
            via.is_none_or(|p| i.protocol == p) && i.methods.iter().any(|m| m.name == name)
        };
        let answers = |t: &Type| self.of(t, decls).any(|i| has(&i));
        if answers(ty) {
            return Some(Cow::Borrowed(ty));
        }
        let base = resolved(ty, decls);
        if answers(&base) {
            return Some(base);
        }
        let unions = self.blocks.iter().filter(has).map(|i| &i.ty);
        one_union(ty, unions, decls).map(Cow::Owned)
    }

    /// Returns the flattened name of `method` in `impl protocol for ty`, or
    /// `None` where `ty` has no such impl or the impl no such method.
    pub fn method(
        &self,
        protocol: &str,
        ty: &Type,
        method: &str,
        decls: &dyn Decls,
    ) -> Option<String> {
        let imp = self.get(protocol, ty, decls)?;
        (imp.methods.iter().any(|m| m.name == method))
            .then(|| imp.member(method))
            .flatten()
    }

    /// The impls of `protocol` that serve `ty`: more than one where their
    /// members take different operands ([`ImplBlock::selector`]).
    pub fn all<'s, 'q>(
        &'s self,
        protocol: &'q str,
        ty: &'q Type,
        decls: &'q dyn Decls,
    ) -> impl Iterator<Item = &'s ImplBlock> + use<'s, 'q> {
        self.of(ty, decls).filter(move |i| i.protocol == protocol)
    }

    /// The impl of `protocol` whose `method` takes `recv` and `operand`, that
    /// member, and its result at the two types ([`first_reading`]). It
    /// allocates nothing for a type that declares no such impl, so a path may
    /// ask it of every operator.
    pub fn taking<'s>(
        &'s self,
        protocol: &'s str,
        method: &str,
        recv: &Type,
        operand: &Type,
        decls: &dyn Decls,
    ) -> Option<(&'s ImplBlock, &'s Function, Type)> {
        if !self.any_of(protocol) {
            return None;
        }
        first_reading(recv, operand, decls, |recv, operand| {
            self.all(protocol, recv, decls).find_map(|i| {
                let f = i.methods.iter().find(|m| m.name == method)?;
                let solved = i.takes(f, recv, operand)?;
                Some((i, f, substitute(&f.ret, &solved)))
            })
        })
    }

    /// The impl of `protocol` whose `method` takes `recv` alone, that member,
    /// and its result, as [`Impls::taking`] answers them for two operands.
    pub fn unary<'s>(
        &'s self,
        protocol: &'s str,
        method: &str,
        recv: &Type,
        decls: &dyn Decls,
    ) -> Option<(&'s ImplBlock, &'s Function, Type)> {
        if !self.any_of(protocol) {
            return None;
        }
        let of = |recv: &Type| {
            let i = self.get(protocol, recv, decls)?;
            let f = i.methods.iter().find(|m| m.name == method)?;
            Some((i, f, under_head(i, recv, &f.ret)))
        };
        of(recv).or_else(|| of(&resolved(recv, decls)))
    }

    /// The one impl whose member `name` a call on `recv` runs, of `protocol`
    /// where the call names one or a bound picks it. Several impls of one
    /// protocol differ by the operand they take, so `operand` is asked only
    /// then. `None` where none or more than one answers.
    pub fn answering(
        &self,
        recv: &Type,
        name: &str,
        protocol: Option<&str>,
        operand: impl FnOnce() -> Option<Type>,
        decls: &dyn Decls,
    ) -> Option<&ImplBlock> {
        let member = |i: &'_ ImplBlock| i.methods.iter().position(|m| m.name == name);
        let mut held = (self.of(recv, decls))
            .filter(|i| protocol.is_none_or(|p| i.protocol == p) && member(i).is_some());
        let (first, second) = (held.next()?, held.next());
        let Some(second) = second else {
            return Some(first);
        };
        let held: Vec<_> = [first, second].into_iter().chain(held).collect();
        first_reading(recv, &operand()?, decls, |recv, operand| {
            let mut takes = (held.iter().copied()).filter(|i| {
                member(i).is_some_and(|m| i.takes(&i.methods[m], recv, operand).is_some())
            });
            match (takes.next(), takes.next()) {
                (one, None) => one,
                _ => None,
            }
        })
    }

    /// The type each impl of `protocol` for `recv` takes as the operand of
    /// `method`.
    pub fn operands(
        &self,
        protocol: &str,
        method: &str,
        recv: &Type,
        decls: &dyn Decls,
    ) -> Vec<Type> {
        self.all(protocol, recv, decls)
            .filter_map(|i| {
                let f = i.methods.iter().find(|m| m.name == method)?;
                Some(under_head(i, recv, &f.operands().first()?.ty))
            })
            .collect()
    }

    /// Whether `ty`'s `impl protocol` member `method` only returns its one
    /// parameter ([`crate::ast::Function::returns_its_parameter`]), read from
    /// the impl's body, or from the ambient home's where the program holds the
    /// impl cut of its body ([`crate::prelude::ambient_members`]). A call of
    /// such a member is the value it is handed, so it costs nothing.
    pub fn builds_nothing(
        &self,
        protocol: &str,
        ty: &Type,
        method: &str,
        decls: &dyn Decls,
    ) -> bool {
        let (Type::Named(k) | Type::App(Head::Decl(k), _)) = ty else {
            return false;
        };
        let own = (self.get(protocol, ty, decls))
            .and_then(|i| i.methods.iter().find(|m| m.name == method));
        let written = own.filter(|f| f.body.written().is_some());
        let ambient = || {
            let mut all = crate::prelude::ambient_members().iter();
            all.find(|(p, t, f)| *p == protocol && *t == k.as_str() && f.name == method)
                .map(|(_, _, f)| f)
        };
        written
            .or_else(ambient)
            .is_some_and(|f| f.returns_its_parameter())
    }

    /// Whether the declared type `ty` has an `impl protocol` with the member
    /// `method`. It allocates nothing, so a path may ask it of every operator.
    pub fn has_member(&self, protocol: &str, ty: &Type, method: &str, decls: &dyn Decls) -> bool {
        matches!(ty, Type::Named(_) | Type::App(Head::Decl(_), _))
            && (self.of(ty, decls))
                .any(|i| i.protocol == protocol && i.methods.iter().any(|m| m.name == method))
    }

    /// The value the impl of `ty` binds to its associated constant `name`,
    /// folded ([`assoc_value`]); `None` where no impl of `ty` binds it.
    pub fn assoc_const(
        &self,
        ty: &Type,
        name: &str,
        decls: &dyn Decls,
    ) -> Option<Result<i128, crate::rules::Rule>> {
        let mut consts = self.of(ty, decls).flat_map(|i| &i.consts);
        let (_, t, e) = consts.find(|(c, ..)| c == name)?;
        Some(assoc_value(name, t, e))
    }

    /// Returns `ty`, a member type of `imp`, under the type arguments of the receiver `recv`
    /// ([`Impls::head_args`]). A parameter they leave open stays a parameter.
    pub fn under_head(
        &self,
        protocols: &[crate::ast::ProtocolDecl],
        imp: &ImplBlock,
        recv: &Type,
        ty: &Type,
        decls: &dyn Decls,
    ) -> Type {
        substitute(
            ty,
            &self.head_args(protocols, imp, recv, decls, BOUND_DEPTH),
        )
    }

    /// The type arguments of `imp` at the receiver `recv`: what the head binds, then what a
    /// bound fixes, `A` of `impl<S: Pull<Item = A>, A> Pull for Same<S>`.
    fn head_args(
        &self,
        protocols: &[crate::ast::ProtocolDecl],
        imp: &ImplBlock,
        recv: &Type,
        decls: &dyn Decls,
        depth: usize,
    ) -> HashMap<String, Bound> {
        let mut subst = HashMap::new();
        solve_param(&imp.ty, recv, &mut subst);
        self.solve_bounds_in(protocols, &imp.type_bounds, &mut subst, decls, depth);
        subst
    }

    /// Solves each parameter that only the fixed type of one of `bounds` names from the one
    /// impl of the bounded parameter's type, `T` of `C: Iterate<Item = T>`.
    pub fn solve_bounds(
        &self,
        protocols: &[crate::ast::ProtocolDecl],
        bounds: &crate::ast::Bounds,
        subst: &mut HashMap<String, Bound>,
        decls: &dyn Decls,
    ) {
        self.solve_bounds_in(protocols, bounds, subst, decls, BOUND_DEPTH)
    }

    fn solve_bounds_in(
        &self,
        protocols: &[crate::ast::ProtocolDecl],
        bounds: &crate::ast::Bounds,
        subst: &mut HashMap<String, Bound>,
        decls: &dyn Decls,
        depth: usize,
    ) {
        let fixing = || {
            (bounds.iter())
                .flat_map(|(tp, bs)| bs.iter().map(move |b| (tp, b)))
                .filter(|(_, b)| !b.fixes.is_empty())
        };
        // One solution may bind the parameter another bound is on.
        for _ in fixing() {
            let solved = subst.len();
            for (tp, b) in fixing() {
                let Some(Bound::Type(t)) = subst.get(tp) else {
                    continue;
                };
                let held = self.fixes_in(protocols, &b.protocol, t, decls, depth);
                let [has] = held.as_slice() else { continue };
                for (a, want) in &b.fixes {
                    match (want, has.get(a)) {
                        (Arg::Type(want), Some(Bound::Type(t))) => solve_param(want, t, subst),
                        (Arg::Const(want), Some(n @ Bound::Const(_))) => {
                            if let Some(p) = want.as_param() {
                                subst.entry(p.clone()).or_insert_with(|| n.clone());
                            }
                        }
                        _ => {}
                    }
                }
            }
            if subst.len() == solved {
                return;
            }
        }
    }

    /// What each impl of `protocol` for `ty` fixes its associated types to: the program's
    /// impls, and std/types/builtins' for a built-in type.
    pub fn fixes(
        &self,
        protocols: &[crate::ast::ProtocolDecl],
        protocol: &str,
        ty: &Type,
        decls: &dyn Decls,
    ) -> Vec<HashMap<String, Bound>> {
        self.fixes_in(protocols, protocol, ty, decls, BOUND_DEPTH)
    }

    fn fixes_in(
        &self,
        protocols: &[crate::ast::ProtocolDecl],
        protocol: &str,
        ty: &Type,
        decls: &dyn Decls,
        depth: usize,
    ) -> Vec<HashMap<String, Bound>> {
        let Some(p) = crate::prelude::declared_or(protocols, protocol).filter(|_| depth > 0) else {
            return Vec::new();
        };
        let read = |imp: &ImplBlock, ty: &Type| {
            let args = self.head_args(protocols, imp, ty, decls, depth - 1);
            let under = |t| Bound::from(substitute_arg(&t, &args));
            (assoc_of(p, imp).into_iter())
                .filter_map(|(a, t)| match t {
                    Bound::Type(t) => Some((a, under(Arg::Type(t)))),
                    Bound::Const(n) => Some((a, under(Arg::Const(n)))),
                    _ => None,
                })
                .collect()
        };
        let base = resolved(ty, decls);
        let mut out: Vec<HashMap<String, Bound>> = Vec::new();
        for t in std::iter::once(ty).chain((*ty != *base).then_some(&*base)) {
            out.extend(self.all(protocol, t, decls).map(|i| read(i, t)));
        }
        if let Some(key) = built_in_key(&base).filter(|_| crate::prelude::built_in(protocol, &base))
        {
            let of = |i: &&ImplBlock| i.protocol == protocol && serves(&i.ty, key);
            let impls = crate::prelude::built_in_impls_of(protocol).iter();
            out.extend(impls.filter(of).map(|i| read(i, &base)));
        }
        out
    }

    /// Whether any impl is of `protocol`.
    pub fn any_of(&self, protocol: &str) -> bool {
        self.blocks.iter().any(|b| b.protocol == protocol)
    }

    /// Returns the first impl of `ty` that declares the projection `name`, and
    /// the projection. A builtin container has none: it indexes through the
    /// seeded row.
    /// The linked name of the static member `name`, one with no `self`, of
    /// the impl of the type `b`, or of the constructor `b`'s head, and what
    /// `b` fixes of that impl's own parameters: `N` of `Int<N>` for `Int8`.
    pub fn static_member(
        &self,
        b: &Bound,
        name: &str,
        decls: &dyn Decls,
    ) -> Option<(String, HashMap<String, Bound>)> {
        let mut fixed = HashMap::new();
        let imp = match b {
            Bound::Type(ty) => {
                let on = self.read_as(ty, decls, name, None)?;
                let imp = (self.of(&on, decls)).find(|i| i.has_static(name))?;
                solve_param(&imp.ty, &on, &mut fixed);
                imp
            }
            Bound::Ctor(c) => (self.of(&c.open(), decls)).find(|i| i.has_static(name))?,
            _ => return None,
        };
        Some((imp.member(name)?, fixed))
    }

    /// The impls of the constructor keyed `key` with a static member `name`.
    pub fn statics<'s>(&'s self, key: &str, name: &'s str) -> impl Iterator<Item = &'s ImplBlock> {
        self.of_key(key).filter(move |i| i.has_static(name))
    }

    /// Whether `x.name(..)` on a `ty` may dispatch to a protocol member rather
    /// than to a function of that name: an impl of `ty` has the method, the
    /// language gives it to `ty` or to its base, or `ty` is a type or
    /// constructor parameter, whose bound answers, or an error.
    pub fn answers_dot(&self, ty: &Type, name: &str, decls: &dyn Decls) -> bool {
        matches!(
            ty,
            Type::Param(_) | Type::App(Head::Param(_), _) | Type::Err
        ) || (self.of(ty, decls)).any(|i| i.methods.iter().any(|m| m.name == name))
            || crate::prelude::gives(&resolved(ty, decls), name)
    }

    /// The named part `name` of `ty`, `fn x(modify self) -> modify T` of an `impl T`.
    pub fn part(
        &self,
        ty: &Type,
        name: &str,
        decls: &dyn Decls,
    ) -> Option<(&ImplBlock, &Function)> {
        self.in_places(ty, name, true, decls)
    }

    /// The projection `name` of `ty` that an impl of a protocol holds.
    pub fn place(
        &self,
        ty: &Type,
        name: &str,
        decls: &dyn Decls,
    ) -> Option<(&ImplBlock, &Function)> {
        self.in_places(ty, name, false, decls)
    }

    fn in_places(
        &self,
        ty: &Type,
        name: &str,
        part: bool,
        decls: &dyn Decls,
    ) -> Option<(&ImplBlock, &Function)> {
        if crate::project::is_builtin_container(ty) {
            return None;
        }
        let of = |own: bool| {
            (self
                .of(ty, decls)
                .filter(move |i| i.is_own() == own && i.holds_parts() == part))
            .find_map(|i| Some((i, i.places.iter().find(|f| f.name == name)?)))
        };
        of(true).or_else(|| of(false))
    }
}

impl From<Vec<ImplBlock>> for Impls {
    fn from(blocks: Vec<ImplBlock>) -> Self {
        Impls {
            blocks,
            by_key: Default::default(),
        }
    }
}

impl std::ops::Deref for Impls {
    type Target = Vec<ImplBlock>;
    fn deref(&self) -> &Vec<ImplBlock> {
        &self.blocks
    }
}

impl std::ops::DerefMut for Impls {
    fn deref_mut(&mut self) -> &mut Vec<ImplBlock> {
        self.by_key.take();
        &mut self.blocks
    }
}

/// The blocks alone, so a program's `Debug` text, which keys the generator
/// memo, does not depend on whether a lookup ran.
impl std::fmt::Debug for Impls {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.blocks.fmt(f)
    }
}

impl PartialEq for Impls {
    fn eq(&self, other: &Self) -> bool {
        self.blocks == other.blocks
    }
}

impl IntoIterator for Impls {
    type Item = ImplBlock;
    type IntoIter = std::vec::IntoIter<ImplBlock>;
    fn into_iter(self) -> Self::IntoIter {
        self.blocks.into_iter()
    }
}

impl<'a> IntoIterator for &'a Impls {
    type Item = &'a ImplBlock;
    type IntoIter = std::slice::Iter<'a, ImplBlock>;
    fn into_iter(self) -> Self::IntoIter {
        self.blocks.iter()
    }
}

impl<'a> IntoIterator for &'a mut Impls {
    type Item = &'a mut ImplBlock;
    type IntoIter = std::slice::IterMut<'a, ImplBlock>;
    fn into_iter(self) -> Self::IntoIter {
        std::ops::DerefMut::deref_mut(self).iter_mut()
    }
}

/// The protocol member an [`impl_method_name`] names, or `None` for a name
/// with fewer than two `$`. A derived name (`derive$g$f`) reads as `f`.
pub fn impl_method_member(name: &str) -> Option<&str> {
    let (_, rest) = name.split_once('$')?;
    rest.rsplit_once('$').map(|(_, m)| m)
}

/// Whether the language renders `t` itself; such a type never reaches
/// [`show_dispatch`].
pub fn renders(t: &Type) -> bool {
    t.is_scalar()
}

/// The refusal of `shown` at `t`, a type that does not render.
/// `hidden` where the code read may not read each field of `lacks`.
pub fn needs_show(shown: &str, t: &Type, lacks: &Type, hidden: bool) -> crate::rules::Rule {
    use crate::rules::{rule, DeclName};
    let (shown, found) = (DeclName(shown), t);
    match show_key(lacks) {
        Some(key) if hidden => rule!(NeedsShowHidden, shown, found, key = DeclName(&key)),
        Some(key) => rule!(NeedsShowImpl, shown, found, key = DeclName(&key)),
        None => rule!(NeedsShow, shown, found),
    }
}

/// The type key a refusal names in its `impl Show` hint. A module-prefixed
/// type has no spelling at the call site, so it gets no hint.
pub fn show_key(t: &Type) -> Option<String> {
    type_key(t)
        .filter(|k| !k.contains(['$', '(']))
        .map(std::borrow::Cow::into_owned)
}

/// Whether the language renders a value written `written`, of resolved type
/// `base`: [`renders`] asks `base`, so `type Email = String` renders as a
/// String, unless `written` is a refinement type its home implements `Show` for.
pub fn renders_written(impls: &Impls, written: &Type, base: &Type, decls: &dyn Decls) -> bool {
    use crate::prelude::Role::Show;
    renders(base)
        && (written == base
            || (impls.method(Show.name(), written, Show.member(0), decls)).is_none())
}

/// The `impl Show` method a value renders through, or `None` where the
/// language renders it ([`renders_written`]) or nothing is declared. The impl
/// is keyed by `written`, else by `base`.
pub fn show_dispatch(
    impls: &Impls,
    written: &Type,
    base: &Type,
    decls: &dyn Decls,
) -> Option<String> {
    if renders_written(impls, written, base, decls) {
        return None;
    }
    use crate::prelude::Role::Show;
    let of = |t| impls.method(Show.name(), t, Show.member(0), decls);
    of(written).or_else(|| of(base))
}

/// Returns the `impl Iterate` of `ty`, its flattened `size` name and its
/// `place nth`, or `None` unless the impl has both.
pub fn iterate_impl<'a>(
    impls: &'a Impls,
    ty: &Type,
    decls: &dyn Decls,
) -> Option<(&'a ImplBlock, String, &'a Function)> {
    use crate::prelude::Role::Iterate;
    let key = type_key(ty)?;
    let imp = impls.get(Iterate.name(), ty, decls)?;
    let nth = imp.places.iter().find(|f| f.name == Iterate.member(1))?;
    imp.methods.iter().find(|m| m.name == Iterate.member(0))?;
    Some((
        imp,
        impl_method_name(Iterate.name(), &key, Iterate.member(0)),
        nth,
    ))
}

/// The flattened `turns` and `jobs` of the `impl Lanes` of `ty`: a `for` over such a value
/// counts its turns, which may run at once.
pub fn lanes_impl<'a>(
    impls: &'a Impls,
    ty: &Type,
    decls: &dyn Decls,
) -> Option<(&'a ImplBlock, [String; 2])> {
    use crate::prelude::Role::Lanes;
    let key = type_key(ty)?;
    let imp = impls.get(Lanes.name(), ty, decls)?;
    let has = |i| imp.methods.iter().any(|m| m.name == Lanes.member(i));
    let name = |i| impl_method_name(Lanes.name(), &key, Lanes.member(i));
    (has(0) && has(1)).then(|| (imp, [name(0), name(1)]))
}

/// The first answer of `f` to a receiver and an operand as written, else with
/// either read as its base: a value of a refinement type counts as one of its
/// base, as it does at a parameter. A type that names a tuple is its own type,
/// as any record's is.
pub(crate) fn first_reading<T>(
    recv: &Type,
    operand: &Type,
    decls: &dyn Decls,
    f: impl Fn(&Type, &Type) -> Option<T>,
) -> Option<T> {
    f(recv, operand).or_else(|| {
        let read = |t| match resolved(t, decls) {
            b if matches!(*b, Type::Record(_)) => Cow::Borrowed(t),
            b => b,
        };
        let (r, o) = (read(recv), read(operand));
        (f(recv, &o))
            .or_else(|| f(&r, operand))
            .or_else(|| f(&r, &o))
    })
}

/// What `imp` fixes each associated type of its protocol `p` to: the type it
/// binds, else the type the first position of its members naming one holds,
/// else the protocol's default.
pub fn assoc_of(p: &crate::ast::ProtocolDecl, imp: &ImplBlock) -> HashMap<String, Bound> {
    let declared = |n: &String| p.assoc.iter().any(|(a, _)| a == n);
    let mut fixed: HashMap<String, Bound> = (imp.assoc.iter())
        .filter(|(a, _)| declared(a))
        .map(|(a, t)| (a.clone(), t.clone().into()))
        .collect();
    for sig in &p.methods {
        if fixed.len() == p.assoc.len() {
            break;
        }
        let own = match sig.result_cap {
            Some(_) => &imp.places,
            None => &imp.methods,
        };
        let Some(f) = own.iter().find(|m| m.name == sig.name) else {
            continue;
        };
        let got = match f.params.first() {
            Some(q) if q.name == "self" => f.operands(),
            _ => &f.params[..],
        };
        let positions = std::iter::zip(&sig.params, got.iter().map(|q| &q.ty));
        for (w, g) in positions.chain([(&sig.ret, &f.ret)]) {
            solve_param(w, g, &mut fixed);
        }
        fixed.retain(|n, _| declared(n));
    }
    for (a, d) in &p.assoc {
        if let (Some(d), false) = (d, fixed.contains_key(a)) {
            fixed.insert(a.clone(), Bound::Type(with_self(d.clone(), &imp.ty)));
        }
    }
    fixed
}

/// How many impls deep a bound is solved through: `Same<Same<One>>` asks two.
const BOUND_DEPTH: usize = 64;

/// Returns `ty`, a member type of `imp`, under what the head of `imp` binds at the
/// receiver `recv`: `impl<T> .. for Slots<T>` against `Slots<Person>` makes
/// `T` `Person`. [`Impls::under_head`] also solves what only a bound fixes.
fn under_head(imp: &ImplBlock, recv: &Type, ty: &Type) -> Type {
    let mut subst = HashMap::new();
    solve_param(&imp.ty, recv, &mut subst);
    substitute(ty, &subst)
}

/// The inclusive `(min, max)` a `where` predicate implies, from `value OP N`
/// comparisons in either order under `&&`. `N` may be negated or a byte
/// literal; any other clause contributes no bound, and neither does one of `base`
/// that no `Int64` holds.
pub fn predicate_bounds(pred: &Expr, base: &Type) -> (Option<i64>, Option<i64>) {
    if let Expr::Binary { op, lhs, rhs, .. } = pred {
        if *op == BinOp::And {
            let (l0, l1) = predicate_bounds(lhs, base);
            let (r0, r1) = predicate_bounds(rhs, base);
            return (l0.or(r0), l1.or(r1));
        }
        return match value_cmp(*op, lhs, rhs, is_value, int_lit) {
            Some((_, n)) if is_wrapped(n, base) => (None, None),
            Some((c, n)) => c.bounds(n),
            None => (None, None),
        };
    }
    (None, None)
}

/// The values a `where` predicate over `base` allows, where it is `value == L`, or an `||`
/// of such comparisons: the finite set a literal type or a union of them holds.
pub fn predicate_literals(pred: &Expr, base: &Type) -> Option<Vec<Literal>> {
    let Expr::Binary { op, lhs, rhs, .. } = pred else {
        return None;
    };
    match op {
        BinOp::Or => {
            let mut ls = predicate_literals(lhs, base)?;
            for l in predicate_literals(rhs, base)? {
                if !ls.contains(&l) {
                    ls.push(l);
                }
            }
            Some(ls)
        }
        BinOp::Eq if is_value(lhs) => Some(vec![Literal::of(rhs, base)?]),
        BinOp::Eq if is_value(rhs) => Some(vec![Literal::of(lhs, base)?]),
        _ => None,
    }
}

fn literal_json(l: &Literal) -> String {
    match l {
        Literal::Str(s) => format!("\"{}\"", json_escape(s)),
        Literal::Int(_) | Literal::Bool(_) => l.to_string(),
    }
}

/// The comparison `lhs OP rhs` read as `v OP' n`, where `is_v` picks the
/// side `v` and `lit` reads the other.
fn value_cmp<T>(
    op: BinOp,
    lhs: &Expr,
    rhs: &Expr,
    is_v: fn(&Expr) -> bool,
    lit: impl Fn(&Expr) -> Option<T>,
) -> Option<(Cmp, T)> {
    let c = op.compare()?;
    match (lhs, rhs) {
        (l, r) if is_v(l) => Some((c, lit(r)?)),
        (l, r) if is_v(r) => Some((c.converse(), lit(l)?)),
        _ => None,
    }
}

/// The `multipleOf` a predicate implies: `value % K == 0` (in a conjunction).
fn predicate_multiple_of(pred: &Expr) -> Option<i64> {
    if let Expr::Binary { op, lhs, rhs, .. } = pred {
        match op {
            BinOp::And => return predicate_multiple_of(lhs).or_else(|| predicate_multiple_of(rhs)),
            BinOp::Eq => {
                if let Expr::Binary {
                    op: BinOp::Rem,
                    lhs: base,
                    rhs: k,
                    ..
                } = &**lhs
                {
                    if matches!(&**base, Expr::Var { name, .. } if name == "value")
                        && matches!(&**rhs, Expr::Int(0, _))
                    {
                        if let Expr::Int(kv, _) = &**k {
                            return Some(*kv);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    None
}

/// The inclusive `(minLength, maxLength)` a predicate implies via
/// `value.byteLength OP N` comparisons.
fn predicate_length_bounds(pred: &Expr) -> (Option<i64>, Option<i64>) {
    if let Expr::Binary { op, lhs, rhs, .. } = pred {
        if *op == BinOp::And {
            let (l0, l1) = predicate_length_bounds(lhs);
            let (r0, r1) = predicate_length_bounds(rhs);
            return (l0.or(r0), l1.or(r1));
        }
        if let Some((c, n)) = value_cmp(*op, lhs, rhs, is_length_of_value, int_lit) {
            return c.bounds(n);
        }
    }
    (None, None)
}

/// The pairs of names a predicate conjunction states equal lengths of:
/// `a.length == b.length`, either side `byteLength`.
pub fn predicate_equal_lengths(pred: &Expr) -> Vec<(String, String)> {
    let Expr::Binary { op, lhs, rhs, .. } = pred else {
        return Vec::new();
    };
    let length_of = |e: &Expr| match e {
        Expr::Field { expr, field, .. } if crate::prelude::is_length(field) => match &**expr {
            Expr::Var { name, .. } => Some(name.clone()),
            _ => None,
        },
        _ => None,
    };
    match op {
        BinOp::And => {
            let mut out = predicate_equal_lengths(lhs);
            out.extend(predicate_equal_lengths(rhs));
            out
        }
        BinOp::Eq => length_of(lhs).zip(length_of(rhs)).into_iter().collect(),
        _ => Vec::new(),
    }
}

/// The first `value =~ "..."` pattern in a predicate conjunction, unanchored.
pub(crate) fn predicate_pattern(pred: &Expr) -> Option<String> {
    if let Expr::Binary { op, lhs, rhs, .. } = pred {
        match op {
            BinOp::And => return predicate_pattern(lhs).or_else(|| predicate_pattern(rhs)),
            BinOp::Match => {
                if matches!(&**lhs, Expr::Var { name, .. } if name == "value") {
                    if let Expr::Str(pat, _) = &**rhs {
                        return Some(pat.clone());
                    }
                }
            }
            _ => {}
        }
    }
    None
}

/// The surface spelling of a schema base type (what `Schema.base` reports).
fn base_spelling(ty: &Type) -> &'static str {
    match ty {
        Type::Int => "Int64",
        Type::IntN {
            bits: 8,
            signed: true,
        } => "Int8",
        Type::IntN {
            bits: 16,
            signed: true,
        } => "Int16",
        Type::IntN {
            bits: 32,
            signed: true,
        } => "Int32",
        Type::IntN {
            bits: 8,
            signed: false,
        } => "UInt8",
        Type::IntN {
            bits: 16,
            signed: false,
        } => "UInt16",
        Type::IntN {
            bits: 32,
            signed: false,
        } => "UInt32",
        Type::IntN {
            bits: 64,
            signed: false,
        } => "UInt64",
        Type::IntN { .. } => "?",
        Type::Float => "Float64",
        Type::Float32 => "Float32",
        Type::Bool => "Bool",
        t if t.is_string() => crate::ast::STRING,
        Type::Record(fs) if positional(fs) => "tuple",
        Type::Record(_) => "record",
        Type::Union(_) => "union",
        _ => "?",
    }
}

/// The numbers `rule` states about a value, under the names [`schema_struct_lit`] gives them.
pub fn rule_values(rule: &Expr, base: &Type) -> Vec<(&'static str, i64)> {
    let (min, max) = predicate_bounds(rule, base);
    let (min_length, max_length) = predicate_length_bounds(rule);
    let all = [
        ("min", min),
        ("max", max),
        ("multipleOf", predicate_multiple_of(rule)),
        ("minLength", min_length),
        ("maxLength", max_length),
    ];
    all.into_iter().filter_map(|(n, v)| Some((n, v?))).collect()
}

/// Builds the `Schema { .. }` literal `schemaOf<T>()` reflects: the type's
/// name, base spelling, `///` doc, and what its `where` predicate implies.
pub fn schema_struct_lit(decl: &TypeDecl) -> Expr {
    let pred = decl.predicate.as_deref();
    let (min, max) = pred.map_or((None, None), |p| predicate_bounds(p, &decl.base));
    let (min_len, max_len) = pred.map_or((None, None), |p| predicate_length_bounds(p));
    let multiple_of = pred.and_then(predicate_multiple_of);
    let pattern = pred.and_then(predicate_pattern);
    let opt = |n: Option<i64>| match n {
        Some(v) => crate::sums::some(Expr::int(v)),
        None => crate::sums::none(),
    };
    let opt_str = |s: Option<String>| match s {
        Some(v) => crate::sums::some(Expr::str(v)),
        None => crate::sums::none(),
    };
    Expr::StructLit {
        id: Id::NEW,
        alias: None,
        name: "Schema".to_string(),
        fields: vec![
            ("name".to_string(), Expr::str(decl.written())),
            (
                "base".to_string(),
                Expr::str(base_spelling(&decl.base).to_string()),
            ),
            ("doc".to_string(), opt_str(decl.doc.clone())),
            ("min".to_string(), opt(min)),
            ("max".to_string(), opt(max)),
            ("multipleOf".to_string(), opt(multiple_of)),
            ("minLength".to_string(), opt(min_len)),
            ("maxLength".to_string(), opt(max_len)),
            ("pattern".to_string(), opt_str(pattern)),
        ],
        line: 0,
    }
}

/// Renders the JSON Schema (draft 2020-12) document `jsonSchema<T>()` folds
/// to. A record is an `object` whose `required` list holds its non-`Option`
/// fields; a `where` predicate contributes its bounds.
pub fn json_schema_string(decl: &TypeDecl, types: &dyn Decls) -> String {
    let dialect = "\"$schema\":\"https://json-schema.org/draft/2020-12/schema\"";
    let mut cx = SchemaCx {
        types,
        root: &decl.name,
        defs: Vec::new(),
    };
    // Inside the expansion `Named(root)` is a back-edge: `{"$ref":"#"}`.
    let inner = named_schema(decl, &mut cx);
    // `$defs` goes last, as the JSON Schema importer writes it back.
    let body = if cx.defs.is_empty() {
        inner
    } else {
        let defs: Vec<String> = cx
            .defs
            .iter()
            .map(|d| {
                format!(
                    "\"{}\":{}",
                    json_escape(&d.key),
                    d.body.as_deref().unwrap_or("{}")
                )
            })
            .collect();
        format!(
            "{},\"$defs\":{{{}}}}}",
            &inner[..inner.len() - 1],
            defs.join(",")
        )
    };
    if body == "{}" {
        format!("{{{dialect}}}")
    } else {
        // The dialect goes first.
        format!("{{{dialect},{}", &body[1..])
    }
}

struct SchemaCx<'a> {
    types: &'a dyn Decls,
    /// A back-edge to the root renders `{"$ref":"#"}`.
    root: &'a str,
    /// Every non-root named type in first-encounter order, with its schema.
    /// `None` means it is being rendered, so a cycle takes the `$ref` and
    /// terminates.
    defs: Vec<Def>,
}

/// One entry of [`SchemaCx::defs`].
struct Def {
    /// The type as the program links it.
    linked: String,
    /// The key the document gives it: the name its module wrote, numbered
    /// where another type of the document has that name.
    key: String,
    body: Option<String>,
}

impl SchemaCx<'_> {
    /// The `$ref` to the type `linked`, whose schema `render` writes the first
    /// time the document names it.
    fn def(
        &mut self,
        linked: &str,
        name: &str,
        render: impl FnOnce(&mut Self) -> String,
    ) -> String {
        let at = match self.defs.iter().position(|d| d.linked == linked) {
            Some(at) => at,
            None => {
                let at = self.defs.len();
                let taken = |k: &str| self.defs.iter().any(|d| d.key == k);
                let numbered = (2..).map(|n| format!("{name}_{n}"));
                let key = std::iter::once(name.to_string()).chain(numbered);
                let key = key.into_iter().find(|k| !taken(k)).expect("a free name");
                self.defs.push(Def {
                    linked: linked.to_string(),
                    key,
                    body: None,
                });
                self.defs[at].body = Some(render(self));
                at
            }
        };
        format!(
            "{{\"$ref\":\"#/$defs/{}\"}}",
            json_escape(&self.defs[at].key)
        )
    }
}

/// The JSON Schema object for a type. A named type renders as a `$ref` into
/// [`SchemaCx::defs`], except a synthetic refinement helper (`User.age`) and
/// a union or a literal `ctor::name_unions` declared, which stay inline.
/// [`crate::codec::wire`] decides the shape; this only spells it.
fn type_schema(ty: &Type, cx: &mut SchemaCx) -> String {
    match ty {
        // A `String` is the wire's string, whatever its bytes' declaration says.
        Type::Named(n) if !ty.is_string() => {
            if n == cx.root {
                return "{\"$ref\":\"#\"}".to_string();
            }
            let types = cx.types;
            let unnamed = |d: &TypeDecl| d.line == 0 && d.predicate.is_some();
            if is_synthetic(n) || types.decl(n).is_some_and(unnamed) {
                return match types.decl(n) {
                    Some(d) => named_schema(d, cx),
                    None => "{}".to_string(),
                };
            }
            match types.decl(n) {
                Some(d) => cx.def(n, d.written(), |cx| named_schema(d, cx)),
                None => "{}".to_string(),
            }
        }
        // An instance that holds itself goes among the named types, under its
        // spelling as one identifier.
        Type::App(Head::Decl(n), _) if holds_itself(n, cx.types) => {
            let spelled = ty.to_string();
            if spelled == cx.root {
                return "{\"$ref\":\"#\"}".to_string();
            }
            let mut written = ty.clone();
            walk_type_mut(&mut written, &mut |t| {
                if let Type::Named(n) | Type::App(Head::Decl(n), _) = t {
                    if let Some(d) = cx.types.decl(n) {
                        *n = d.written().into();
                    }
                }
            });
            let written = written.to_string();
            let words = written.split(|c: char| !c.is_ascii_alphanumeric());
            let words: Vec<&str> = words.filter(|w| !w.is_empty()).collect();
            cx.def(&spelled, &words.join("_"), |cx| wire_schema(ty, &[], cx))
        }
        _ => wire_schema(ty, &[], cx),
    }
}

/// Whether the declaration `name` reaches itself through the types it writes.
fn holds_itself(name: &str, types: &dyn Decls) -> bool {
    let (mut seen, mut next) = (Vec::new(), vec![name.to_string()]);
    while let Some(n) = next.pop() {
        let Some(d) = types.decl(&n) else { continue };
        walk_type(&d.base, &mut |t| {
            next.extend(decl_name(t).map(String::from))
        });
        if next.iter().any(|m| m == name) {
            return true;
        }
        seen.push(n);
        next.retain(|m| !seen.contains(m));
    }
    false
}

/// `ty` with no rule in it: a `where` type is its base, and a record, an array, an `Option`,
/// a `Result` and a map hold such parts. `None` where that is `ty` itself. A union of records
/// and a type that holds itself keep their names, and so their rules.
pub fn unruled(ty: &Type, types: &dyn Decls) -> Option<Type> {
    if let Type::Lazy(t) = ty {
        return unruled(t, types);
    }
    let decl = decl_name(ty).and_then(|n| types.decl(n));
    if decl.is_some_and(|d| holds_itself(&d.name, types)) || form_of(ty, types).is_some() {
        return None;
    }
    let r = resolve(ty, types);
    if decl.is_some_and(|d| d.predicate.is_some()) {
        return Some(unruled(&r, types).unwrap_or(r));
    }
    if let Some(t) = option_payload(&r) {
        return unruled(t, types).map(Type::option);
    }
    if let Some((t, e)) = result_payloads(&r) {
        let (a, b) = (unruled(t, types), unruled(e, types));
        return (a.is_some() || b.is_some())
            .then(|| Type::result(a.unwrap_or(t.clone()), b.unwrap_or(e.clone())));
    }
    if let Some(t) = r.array_of() {
        return unruled(t, types).map(Type::array);
    }
    if let Some((of @ Intrinsic::ArrayN, t, n)) = r.as_inline() {
        return unruled(t, types).map(|t| Type::inline(of, t, n));
    }
    if let Some((k, v)) = r.map_of() {
        let (a, b) = (unruled(k, types), unruled(v, types));
        return (a.is_some() || b.is_some())
            .then(|| Type::map(a.unwrap_or(k.clone()), b.unwrap_or(v.clone())));
    }
    let Type::Record(fs) = &r else { return None };
    if written_cases(ty, types).is_some() {
        return None;
    }
    let bare: Vec<_> = fs.iter().map(|f| unruled(&f.ty, types)).collect();
    bare.iter().any(Option::is_some).then(|| {
        let fields = fs.iter().zip(bare).map(|(f, t)| Field {
            name: f.name.clone(),
            ty: t.unwrap_or_else(|| f.ty.clone()),
            placed: f.placed,
        });
        Type::Record(fields.collect())
    })
}

/// The JSON Schema object for what `ty` writes, spelled out in place, with
/// `docs` as the descriptions of its fields or variants.
fn wire_schema(ty: &Type, docs: &[MemberDoc], cx: &mut SchemaCx) -> String {
    // A schema describes what is written: the encode direction.
    match crate::codec::wire(ty, cx.types, false) {
        // A sized int's width bounds are part of the contract; Int64's are
        // not.
        Ok(Wire::Int) => "{\"type\":\"integer\"}".to_string(),
        Ok(Wire::IntN { bits, signed }) => intn_schema(bits, signed, &[]),
        Ok(Wire::Float | Wire::Float32) => "{\"type\":\"number\"}".to_string(),
        Ok(Wire::Bool) => "{\"type\":\"boolean\"}".to_string(),
        Ok(Wire::Str) => "{\"type\":\"string\"}".to_string(),
        // Optionality is omission from the object's `required` list.
        Ok(Wire::Option(inner)) => type_schema(&inner, cx),
        Ok(Wire::FixedArray(inner, n)) => format!(
            "{{\"type\":\"array\",\"items\":{},\"minItems\":{n},\"maxItems\":{n}}}",
            type_schema(&inner, cx)
        ),
        Ok(Wire::Array(inner)) => {
            format!(
                "{{\"type\":\"array\",\"items\":{}}}",
                type_schema(&inner, cx)
            )
        }
        Ok(Wire::Map(key, val)) => {
            // The texts a key is written as.
            let names = match crate::codec::wire(&key, cx.types, false) {
                Ok(Wire::Int | Wire::IntN { signed: true, .. }) => {
                    r#""propertyNames":{"pattern":"^-?(0|[1-9][0-9]*)$"},"#
                }
                Ok(Wire::IntN { .. }) => r#""propertyNames":{"pattern":"^(0|[1-9][0-9]*)$"},"#,
                Ok(Wire::Bool) => r#""propertyNames":{"enum":["true","false"]},"#,
                _ => "",
            };
            let val = type_schema(&val, cx);
            format!(r#"{{"type":"object",{names}"additionalProperties":{val}}}"#)
        }
        Ok(Wire::Record(fields)) => record_schema(&fields, docs, cx),
        Ok(Wire::Result(ok, err)) => {
            let sum = crate::sums::result();
            let of =
                |case: &str, p: &Type, cx: &mut SchemaCx| tagged_schema(case, type_schema(p, cx));
            let ok = of(sum.success(), &ok, cx);
            let err = of(sum.failure(), &err, cx);
            format!("{{\"oneOf\":[{ok},{err}]}}")
        }
        Ok(Wire::Form(form)) => type_schema(&form, cx),
        Ok(Wire::Cases(ms, tag)) => cases_schema(&ms, tag.is_some(), cx),
        // No wire form: `{}`, "anything".
        Err(_) => "{}".to_string(),
    }
}

/// The schema of an object of one property, the case `name` over `payload`.
fn tagged_schema(name: &str, payload: String) -> String {
    format!(
        "{{\"type\":\"object\",\"properties\":{{\"{name}\":{payload}}},\"required\":[\"{name}\"]}}"
    )
}

/// The schema for a union of records, in the order its members are written.
/// Where a field of their own tells the members apart, each is its record's
/// schema; else each is an object of one property, the member's name, and a
/// record with no field a `const` of it.
fn cases_schema(ms: &[Type], flat: bool, cx: &mut SchemaCx) -> String {
    let types = cx.types;
    let name = |m: &Type| json_escape(written_name(m, types).unwrap_or_default());
    let unit = |m: &Type| record_fields(m, types).is_none_or(|fs| fs.is_empty());
    let doc = |m: &Type| types.decl(decl_name(m)?)?.doc.clone();
    // An `enum` of names holds no description.
    if ms.iter().all(|m| unit(m) && doc(m).is_none()) {
        let names: Vec<String> = ms.iter().map(|m| format!("\"{}\"", name(m))).collect();
        return format!("{{\"enum\":[{}]}}", names.join(","));
    }
    let branches: Vec<String> = (ms.iter())
        .map(|m| match (flat, unit(m), name(m)) {
            (true, ..) => type_schema(m, cx),
            (_, true, n) => described(format!("{{\"const\":\"{n}\"}}"), doc(m).as_deref()),
            (_, _, n) => tagged_schema(&n, type_schema(m, cx)),
        })
        .collect();
    format!("{{\"oneOf\":[{}]}}", branches.join(","))
}

/// The schema for a sized integer: its width bounds, where `extra` (the
/// predicate's constraints) does not already bound that side. `UInt64` gets no
/// `maximum`: 2^64 - 1 is no `Int64` literal, so it cannot be re-imported.
fn intn_schema(bits: u8, signed: bool, extra: &[(String, String)]) -> String {
    const BOUND_KEYS: [&str; 4] = ["minimum", "exclusiveMinimum", "maximum", "exclusiveMaximum"];
    let mut parts = vec!["\"type\":\"integer\"".to_string()];
    let has = |k: &str| extra.iter().any(|(ek, _)| ek == k);
    // The importer's canonical key order, so emit, import, re-emit is byte
    // stable. Shifting the i64 extremes works at every width; `1 << 64` would
    // overflow.
    for key in BOUND_KEYS {
        if let Some((_, v)) = extra.iter().find(|(ek, _)| ek == key) {
            parts.push(format!("\"{key}\":{v}"));
        } else if key == "minimum" && !has("exclusiveMinimum") {
            let lo: i64 = if signed { i64::MIN >> (64 - bits) } else { 0 };
            parts.push(format!("\"minimum\":{lo}"));
        } else if key == "maximum" && !has("exclusiveMaximum") && !(bits == 64 && !signed) {
            let hi: i64 = if signed {
                i64::MAX >> (64 - bits)
            } else {
                (1i64 << bits) - 1
            };
            parts.push(format!("\"maximum\":{hi}"));
        }
    }
    for (k, v) in extra {
        if !BOUND_KEYS.contains(&k.as_str()) {
            parts.push(format!("\"{k}\":{v}"));
        }
    }
    format!("{{{}}}", parts.join(","))
}

/// The schema for a named declaration: a validated scalar carries its `where`
/// constraints; anything else defers to its base.
fn named_schema(decl: &TypeDecl, cx: &mut SchemaCx) -> String {
    let schema = decl_schema(decl, cx);
    described(schema, decl.doc.as_deref())
}

/// The object `schema` with `doc` as its `description`, which goes first.
fn described(schema: String, doc: Option<&str>) -> String {
    let Some(doc) = doc else {
        return schema;
    };
    let text = format!("{{\"description\":\"{}\"", json_escape(doc));
    match &schema[1..] {
        "}" => text + "}",
        rest => format!("{text},{rest}"),
    }
}

/// [`named_schema`] without the declaration's own doc.
fn decl_schema(decl: &TypeDecl, cx: &mut SchemaCx) -> String {
    if let Some(f) = cx.types.form(decl) {
        return type_schema(&f.form, cx);
    }
    if let Some(ls) = (decl.predicate.as_ref())
        .and_then(|p| predicate_literals(p, &resolve(&decl.base, cx.types)))
    {
        let ls: Vec<String> = ls.iter().map(literal_json).collect();
        return match &ls[..] {
            [l] => format!("{{\"const\":{l}}}"),
            ls => format!("{{\"enum\":[{}]}}", ls.join(",")),
        };
    }
    if !decl.members.is_empty() {
        let ms: Vec<String> = decl.members.iter().map(|m| type_schema(m, cx)).collect();
        return format!("{{\"anyOf\":[{}]}}", ms.join(","));
    }
    let pred = decl.predicate.as_deref();
    match &decl.base {
        Type::Int => scalar_with_constraints("integer", pred),
        Type::IntN { bits, signed } => {
            let mut cs = Vec::new();
            let complete = pred
                .map(|p| collect_constraints(p, &decl.base, &mut cs))
                .unwrap_or(true);
            let s = intn_schema(*bits, *signed, &cs);
            if complete {
                s
            } else {
                format!(
                    "{},{}}}",
                    &s[..s.len() - 1],
                    unmapped_comment(pred.unwrap())
                )
            }
        }
        Type::Float | Type::Float32 => scalar_with_constraints("number", pred),
        Type::Bool => "{\"type\":\"boolean\"}".to_string(),
        t if t.is_string() => string_with_constraints(pred),
        // JSON Schema cannot relate properties, so a record's `where` becomes
        // a `$comment`.
        Type::Record(fields) if pred.is_some() => {
            let obj = record_schema(fields, &decl.member_docs, cx);
            let comment = unmapped_comment(pred.unwrap());
            format!("{}{}}}", &obj[..obj.len() - 1], format!(",{comment}"))
        }
        t @ (Type::Record(_) | Type::Enum(_)) => wire_schema(t, &decl.member_docs, cx),
        other => type_schema(other, cx),
    }
}

/// The schema for a `String` refinement: `value.byteLength` bounds become
/// `minLength`/`maxLength` and `value =~` patterns `pattern` (several under
/// `allOf`); anything else, a `$comment`. `byteLength` counts bytes and JSON
/// Schema counts code points, so the two agree on ASCII only; the runtime check
/// is the source of truth.
fn string_with_constraints(pred: Option<&Expr>) -> String {
    let mut parts = vec!["\"type\":\"string\"".to_string()];
    if let Some(p) = pred {
        let mut cs = Vec::new();
        let complete = collect_string_constraints(p, &mut cs);
        // An object allows one `pattern`.
        let patterns: Vec<String> = cs
            .iter()
            .filter(|(k, _)| k == "pattern")
            .map(|(_, v)| v.clone())
            .collect();
        for (k, v) in &cs {
            if k != "pattern" {
                parts.push(format!("\"{k}\":{v}"));
            }
        }
        match patterns.len() {
            0 => {}
            1 => parts.push(format!("\"pattern\":{}", patterns[0])),
            _ => {
                let branches: Vec<String> = patterns
                    .iter()
                    .map(|p| format!("{{\"pattern\":{p}}}"))
                    .collect();
                parts.push(format!("\"allOf\":[{}]", branches.join(",")));
            }
        }
        if !complete {
            parts.push(unmapped_comment(p));
        }
    }
    format!("{{{}}}", parts.join(","))
}

/// Collects a `String` predicate's length bounds and patterns, returning
/// whether it was captured in full.
fn collect_string_constraints(pred: &Expr, out: &mut Vec<(String, String)>) -> bool {
    let Expr::Binary { op, lhs, rhs, .. } = pred else {
        return false;
    };
    if *op == BinOp::And {
        let a = collect_string_constraints(lhs, out);
        let b = collect_string_constraints(rhs, out);
        return a && b;
    }
    // `=~` is a full match and a JSON Schema pattern a search, so the pattern is
    // anchored around a group: `^a|b$` would anchor each branch on one side only.
    if *op == BinOp::Match {
        if is_value(lhs) {
            if let Expr::Str(pat, _) = &**rhs {
                out.push((
                    "pattern".to_string(),
                    format!("\"{}\"", json_escape(&format!("^(?:{pat})$"))),
                ));
                return true;
            }
        }
        return false;
    }
    match value_cmp(*op, lhs, rhs, is_length_of_value, int_lit).map(|(c, n)| c.bounds(n)) {
        Some((Some(n), _)) => push_true(out, "minLength", n.to_string()),
        Some((_, Some(n))) => push_true(out, "maxLength", n.to_string()),
        _ => false,
    }
}

fn is_length_of_value(e: &Expr) -> bool {
    matches!(e, Expr::Field { expr, field, .. } if field == crate::prelude::BYTE_LENGTH && is_value(expr))
}

/// An integer or byte literal, possibly negated, as an `i64`.
fn int_lit(e: &Expr) -> Option<i64> {
    match e {
        Expr::Int(n, _) => Some(*n),
        Expr::Byte(b, _) => Some(*b as i64),
        Expr::Unary {
            op: UnOp::Neg,
            expr,
            ..
        } => match &**expr {
            Expr::Int(n, _) => Some(-n),
            Expr::Byte(b, _) => Some(-(*b as i64)),
            _ => None,
        },
        _ => None,
    }
}

/// The schema for a scalar refinement. A predicate the keywords cannot capture
/// in full (a disjunction) adds a `$comment` with the exact source predicate.
fn scalar_with_constraints(tyname: &str, pred: Option<&Expr>) -> String {
    let mut parts = vec![format!("\"type\":\"{tyname}\"")];
    if let Some(p) = pred {
        let mut cs = Vec::new();
        let complete = collect_constraints(p, &Type::Int, &mut cs);
        for (k, v) in cs {
            parts.push(format!("\"{k}\":{v}"));
        }
        if !complete {
            parts.push(unmapped_comment(p));
        }
    }
    format!("{{{}}}", parts.join(","))
}

fn unmapped_comment(pred: &Expr) -> String {
    let text = format!("constrained by: {}", crate::checker::pred_summary(pred));
    format!("\"$comment\":\"{}\"", json_escape(&text))
}

/// Escapes a JSON string value with [`crate::codec::escape_into`], the table
/// the encoders and the strict reader share.
fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    crate::codec::escape_into(s, &mut out);
    out
}

/// A record is an `object`; its non-`Option` fields are `required`.
fn record_schema(fields: &[Field], docs: &[MemberDoc], cx: &mut SchemaCx) -> String {
    // `toJson` forces a `lazy T` field, so it is a `T` on the wire.
    let props: Vec<String> = fields
        .iter()
        .map(|f| {
            let schema = described(type_schema(&forced(&f.ty), cx), doc_in(docs, &f.name));
            format!("\"{}\":{schema}", f.name)
        })
        .collect();
    let required: Vec<String> = fields
        .iter()
        .filter(|f| option_payload(&forced(&f.ty)).is_none())
        .map(|f| format!("\"{}\"", f.name))
        .collect();
    let req = if required.is_empty() {
        String::new()
    } else {
        format!(",\"required\":[{}]", required.join(","))
    };
    format!(
        "{{\"type\":\"object\",\"properties\":{{{}}}{}}}",
        props.join(","),
        req
    )
}

/// Collects a `where` predicate's numeric constraints (bounds, `multipleOf`,
/// `not: {const}`) under `&&`, returning whether it was captured in full.
fn collect_constraints(pred: &Expr, base: &Type, out: &mut Vec<(String, String)>) -> bool {
    let Expr::Binary { op, lhs, rhs, .. } = pred else {
        return false;
    };
    match op {
        BinOp::And => {
            let a = collect_constraints(lhs, base, out);
            let b = collect_constraints(rhs, base, out);
            a && b
        }
        // Only `value % K == 0` maps, to `multipleOf`.
        BinOp::Eq => {
            if let Expr::Binary {
                op: BinOp::Rem,
                lhs: of,
                rhs: k,
                ..
            } = &**lhs
            {
                if is_value(of) && is_zero(rhs) {
                    if let Some(kv) = num_lit(k, base) {
                        out.push(("multipleOf".to_string(), kv));
                        return true;
                    }
                }
            }
            false
        }
        BinOp::NotEq => {
            let lit = match (&**lhs, &**rhs) {
                (l, r) if is_value(l) => num_lit(r, base),
                (l, r) if is_value(r) => num_lit(l, base),
                _ => None,
            };
            match lit {
                Some(n) => {
                    out.push(("not".to_string(), format!("{{\"const\":{n}}}")));
                    true
                }
                None => false,
            }
        }
        _ => match value_cmp(*op, lhs, rhs, is_value, |e| num_lit(e, base)) {
            Some((Cmp::Order { strict, flipped }, n)) => {
                let key = match (flipped, strict) {
                    (false, false) => "minimum",
                    (false, true) => "exclusiveMinimum",
                    (true, false) => "maximum",
                    (true, true) => "exclusiveMaximum",
                };
                push_true(out, key, n)
            }
            _ => false,
        },
    }
}

fn push_true(out: &mut Vec<(String, String)>, key: &str, val: String) -> bool {
    out.push((key.to_string(), val));
    true
}

fn is_value(e: &Expr) -> bool {
    matches!(e, Expr::Var { name, .. } if name == "value")
}

fn is_zero(e: &Expr) -> bool {
    matches!(e, Expr::Int(0, _)) || matches!(e, Expr::Float(f, _) if *f == 0.0)
}

/// Whether `n`, which an integer literal holds, is the two's complement of a `UInt64`
/// above 2^63 - 1.
fn is_wrapped(n: i64, base: &Type) -> bool {
    n < 0
        && matches!(
            base,
            Type::IntN {
                bits: 64,
                signed: false
            }
        )
}

/// A numeric literal of `base`, possibly negated, as a JSON number.
fn num_lit(e: &Expr, base: &Type) -> Option<String> {
    match e {
        Expr::Int(n, _) if is_wrapped(*n, base) => Some((*n as u64).to_string()),
        Expr::Int(n, _) => Some(n.to_string()),
        // A literal is finite, so `{}` is valid JSON.
        Expr::Float(f, _) => Some(format!("{f}")),
        Expr::Unary {
            op: UnOp::Neg,
            expr,
            ..
        } => match &**expr {
            Expr::Int(n, _) => Some((-n).to_string()),
            Expr::Float(f, _) => Some(format!("{}", -f)),
            _ => None,
        },
        _ => None,
    }
}

/// Visits `ty` and every type inside it, outermost first.
pub fn walk_type(ty: &Type, f: &mut impl FnMut(&Type)) {
    f(ty);
    for c in ty.children() {
        walk_type(c, f);
    }
}

/// [`walk_type`], with each type writable. The visitor sees a node before its
/// parts, so a node it replaces is descended as replaced.
pub fn walk_type_mut(ty: &mut Type, f: &mut impl FnMut(&mut Type)) {
    f(ty);
    for c in ty.children_mut() {
        walk_type_mut(c, f);
    }
}

/// Whether the declaration `of` names the type `name`, itself or through a
/// type it names.
pub fn names_type(of: &TypeDecl, name: &str, types: &dyn Decls) -> bool {
    let mut seen: Vec<String> = Vec::new();
    let mut work = vec![of.base.clone()];
    while let Some(ty) = work.pop() {
        walk_type(&ty, &mut |t| {
            if let Some(n) = decl_name(t).filter(|n| !seen.iter().any(|s| s == n)) {
                seen.push(n.to_string());
                work.extend(types.decl(n).map(|d| d.base.clone()));
            }
        });
    }
    seen.iter().any(|s| s == name)
}

/// Where the declaration `d` holds itself, through any types, at an argument
/// that grows, so that reading its fields never ends: the field, the type in it
/// that grows and the parameter it grows from. `type N<T> = { v: T, next:
/// Option<N<(T, T)>> }` does so, and `V<N + 1>` inside `V<N>`.
///
/// A parameter written in an argument leads to the parameter that the argument
/// gives, and the step grows where the argument is more than the parameter
/// alone. The walk ends unless a growing step lies on a cycle (Kennedy and
/// Pierce, "On Decidability of Nominal Subtyping with Variance", 2007).
pub fn grows<'a>(
    d: &'a TypeDecl,
    types: &'a dyn Decls,
) -> Option<(Option<&'a str>, Type, &'a str)> {
    let held = |field: Option<&'a str>, ty: &'a Type| {
        let mut found = None;
        steps(d, ty, &mut |i, app, j, grows| {
            if grows && found.is_none() && leads(types, (decl_name(app), j), (&d.name, i)) {
                found = Some((field, app.clone(), d.type_params[i].name.as_str()));
            }
        });
        found
    };
    match &d.base {
        Type::Record(fs) => fs.iter().find_map(|f| held(Some(&f.name), &f.ty)),
        base => held(None, base),
    }
}

/// Calls `f` for each parameter of `d` written in an argument of a declared
/// type inside `ty`: the parameter's index, the type applied, the argument's
/// index, and whether the argument is more than the parameter alone.
fn steps(d: &TypeDecl, ty: &Type, f: &mut dyn FnMut(usize, &Type, usize, bool)) {
    if d.type_params.is_empty() {
        return;
    }
    let at = |p: &str| d.type_params.iter().position(|q| q.name == p);
    walk_type(ty, &mut |app| {
        let Type::App(Head::Decl(_), args) = app else {
            return;
        };
        for (j, arg) in args.iter().enumerate() {
            match arg {
                Arg::Type(arg) => walk_type(arg, &mut |t| {
                    let Type::Param(p) = t else { return };
                    if let Some(i) = at(p) {
                        f(i, app, j, !matches!(arg, Type::Param(_)));
                    }
                }),
                Arg::Const(n) => n.each_param(&mut |p| {
                    if let Some(i) = at(p) {
                        f(i, app, j, n.as_param().is_none());
                    }
                }),
                Arg::Bool(_) | Arg::Variant(..) => {}
            }
        }
    });
}

/// Whether the parameter `from` of a declaration leads to `to`, by [`steps`].
fn leads(types: &dyn Decls, from: (Option<&str>, usize), to: (&str, usize)) -> bool {
    let Some(name) = from.0 else { return false };
    let mut seen = vec![(name.to_string(), from.1)];
    let mut at = 0;
    while let Some((name, i)) = seen.get(at).cloned() {
        if (name.as_str(), i) == to {
            return true;
        }
        at += 1;
        let Some(d) = types.decl(&name) else { continue };
        steps(d, &d.base, &mut |k, app, j, _| {
            let next = decl_name(app).map(|n| (n.to_string(), j));
            seen.extend(next.filter(|n| k == i && !seen.contains(n)));
        });
    }
    false
}

/// `ty` with each bare `Self` replaced by `by`: in a protocol member, `Self`
/// is the implementing type.
pub fn with_self(mut ty: Type, by: &Type) -> Type {
    walk_type_mut(&mut ty, &mut |x| {
        if matches!(x, Type::Named(n) if n == crate::ast::SELF) {
            *x = by.clone();
        }
    });
    ty
}

/// How deeply `ty` nests: `Int64` is 1, `Array<Int64>` is 2.
pub fn type_depth(ty: &Type) -> usize {
    1 + ty.children().map(type_depth).max().unwrap_or(0)
}

/// The deepest a type may nest in an instantiation. Polymorphic recursion
/// (`f<T>` calling `f<P<T>>`) has no fixed point, and finitely many
/// constructors under a depth bound admit finitely many types, so this bounds
/// the monomorphization worklists. The corpus peaks in single digits.
pub const MONO_DEPTH_LIMIT: usize = 64;

/// The most parts an instantiated type may have once expanded
/// ([`expanded_size`]). Depth alone is not enough: `type P<T> = { a: T, b: T }`
/// nested d deep has 2^d leaves. About a thousand times the corpus's largest.
pub const MONO_SIZE_LIMIT: usize = 65_536;

/// How many parts `ty` has once every named type is expanded, or `None` past
/// `budget`; the walk stops there. A name that recurs at the same
/// [`type_depth`] (`Node` in `Node`) counts as a leaf; `P<X>` in `P<P<X>>` does
/// not.
pub fn expanded_size(ty: &Type, types: &dyn Decls, budget: usize) -> Option<usize> {
    let mut n = 0usize;
    let mut seen: Vec<(crate::ast::Name, usize)> = Vec::new();
    if size_go(ty, types, budget, &mut n, 0, &mut seen) {
        Some(n)
    } else {
        None
    }
}

fn size_go(
    ty: &Type,
    types: &dyn Decls,
    budget: usize,
    n: &mut usize,
    depth: usize,
    seen: &mut Vec<(crate::ast::Name, usize)>,
) -> bool {
    *n += 1;
    // The budget terminates the walk; the depth bound protects the stack.
    if *n > budget || depth > 1024 {
        return false;
    }
    let here = match ty {
        Type::Named(s) | Type::App(Head::Decl(s), _) => Some((s.clone(), type_depth(ty))),
        _ => None,
    };
    if let Some(k) = &here {
        if seen.contains(k) {
            return true;
        }
        seen.push(k.clone());
    }
    let r;
    let t = match ty {
        Type::Named(_)
        | Type::App(Head::Decl(_), _)
        | Type::Omit(..)
        | Type::Pick(..)
        | Type::Merge(..)
        | Type::Partial(_) => {
            r = resolved(ty, types);
            &*r
        }
        other => other,
    };
    let d = depth + 1;
    let ok = t.children().all(|c| size_go(c, types, budget, n, d, seen));
    if here.is_some() {
        seen.pop();
    }
    ok
}

/// Calls `f` with each type, constructor and const parameter `ty` names.
pub fn each_param(ty: &Type, f: &mut impl FnMut(&str)) {
    walk_type(ty, &mut |t| match t {
        Type::Param(p) => f(p),
        Type::App(head, args) => {
            if let Head::Param(p) = head {
                f(p);
            }
            for a in args {
                if let Arg::Const(n) = a {
                    n.each_param(&mut |p| f(p));
                }
            }
        }
        _ => {}
    });
}

/// Whether `ty` mentions a type or const parameter anywhere inside it.
pub fn mentions_param(ty: &Type) -> bool {
    let mut found = false;
    each_param(ty, &mut |_| found = true);
    found
}

/// Whether `ty` names the type, constructor or const parameter `name`.
pub fn names_param(ty: &Type, name: &str) -> bool {
    let mut found = false;
    each_param(ty, &mut |p| found |= p == name);
    found
}

/// Whether the type argument `a` mentions a type or const parameter.
pub fn arg_mentions_param(a: &Arg) -> bool {
    match a {
        Arg::Type(t) => mentions_param(t),
        Arg::Const(n) => n.mentions_param(),
        Arg::Bool(_) | Arg::Variant(..) => false,
    }
}

/// What a parameter is bound to: a type, a constant, or a constructor.
/// A substitution and an instance key hold it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Bound {
    Type(Type),
    Const(Norm),
    Bool(bool),
    /// A fieldless variant: its enum, then its name.
    Variant(String, String),
    Ctor(Ctor),
}

impl From<Arg> for Bound {
    fn from(a: Arg) -> Bound {
        match a {
            Arg::Type(t) => Bound::Type(t),
            Arg::Const(n) => Bound::Const(n),
            Arg::Bool(b) => Bound::Bool(b),
            Arg::Variant(e, v) => Bound::Variant(e, v),
        }
    }
}

impl Bound {
    /// Returns the constant a const binding holds.
    pub fn norm(&self) -> Option<&Norm> {
        match self {
            Bound::Const(n) => Some(n),
            _ => None,
        }
    }

    /// Returns the type a type binding holds.
    pub fn ty(&self) -> Option<&Type> {
        match self {
            Bound::Type(t) => Some(t),
            _ => None,
        }
    }

    /// Returns the type a type binding holds, to rewrite.
    pub fn ty_mut(&mut self) -> Option<&mut Type> {
        match self {
            Bound::Type(t) => Some(t),
            _ => None,
        }
    }

    /// The type argument a binding of a type or const parameter is. Only a
    /// constructor parameter (`F<_>`) is bound to a constructor: a
    /// declaration takes none, and the checker binds a constructor only to
    /// a parameter of that kind.
    pub fn of_param(&self) -> Arg {
        self.arg()
            .expect("a type or const parameter is bound to a type or a constant")
    }

    /// The type argument this binding is; `None` for a constructor.
    pub fn arg(&self) -> Option<Arg> {
        match self {
            Bound::Type(t) => Some(Arg::Type(t.clone())),
            Bound::Const(n) => Some(Arg::Const(n.clone())),
            Bound::Bool(b) => Some(Arg::Bool(*b)),
            Bound::Variant(e, v) => Some(Arg::Variant(e.clone(), v.clone())),
            Bound::Ctor(_) => None,
        }
    }
}

impl std::fmt::Display for Bound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Bound::Type(t) => t.fmt(f),
            Bound::Ctor(c) => c.fmt(f),
            b => b.of_param().fmt(f),
        }
    }
}

/// A head with one argument left open: `Result<_, E>` is `before` [] and
/// `after` [E]. A constructor parameter `F` is `Head::Param("F")` with both
/// empty.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Ctor {
    pub head: Head,
    pub before: Vec<Arg>,
    pub after: Vec<Arg>,
}

impl Ctor {
    /// The constructor parameter `name`.
    pub fn param(name: String) -> Ctor {
        Ctor {
            head: Head::Param(name.into()),
            before: Vec::new(),
            after: Vec::new(),
        }
    }

    /// This constructor as an impl head writes it, `Result<_, E>`.
    pub fn open(&self) -> Type {
        self.apply(vec![Arg::Type(Type::Named(HOLE.into()))])
    }

    /// The type this constructor makes of `args`, the hole's: its head over
    /// `before ++ args ++ after`, a sum's in its enum form.
    pub fn apply(&self, args: Vec<Arg>) -> Type {
        let all: Vec<Arg> = (self.before.iter().cloned())
            .chain(args)
            .chain(self.after.iter().cloned())
            .collect();
        match &self.head {
            Head::Decl(n) => match crate::sums::named(n) {
                Some(sum) if all.iter().all(|a| matches!(a, Arg::Type(_))) => {
                    sum.of(all.into_iter().filter_map(|a| match a {
                        Arg::Type(t) => Some(t),
                        _ => None,
                    }))
                }
                _ => Type::App(self.head.clone(), all.into()),
            },
            _ => Type::App(self.head.clone(), all.into()),
        }
    }
}

impl Ctor {
    /// The constructor an impl head names with its one hole at the top,
    /// `Result<_, E>`; `None` for a head with no hole there.
    pub fn of_head(ty: &Type) -> Option<Ctor> {
        let (head, args) = applied(ty)?;
        let at = args.iter().position(|a| a.ty().is_some_and(is_hole))?;
        Some(Ctor::split(head, args, at).0)
    }

    /// The constructor `head` makes with its argument `at` left open, and
    /// that argument.
    pub fn split(head: Head, mut args: Vec<Arg>, at: usize) -> (Ctor, Arg) {
        let after = args.split_off(at + 1);
        let hole = args.pop().expect("the hole is one of the arguments");
        (
            Ctor {
                head,
                before: args,
                after,
            },
            hole,
        )
    }

    /// The argument index of the hole: how many arguments come before it.
    pub fn hole(&self) -> usize {
        self.before.len()
    }
}

impl std::fmt::Display for Ctor {
    /// Writes the constructor with its hole: `Result<_, E>`, or `F`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Head::Param(_) = self.head {
            return Type::App(self.head.clone(), crate::ast::Args::NONE).fmt(f);
        }
        let hole = Arg::Type(Type::Named("_".into()));
        let mut all = self.before.clone();
        all.push(hole);
        all.extend(self.after.iter().cloned());
        Type::App(self.head.clone(), all.into()).fmt(f)
    }
}

/// Whether the binding `b` mentions a type, const or constructor parameter.
pub fn bound_mentions_param(b: &Bound) -> bool {
    match b {
        Bound::Type(t) => mentions_param(t),
        Bound::Const(n) => n.mentions_param(),
        Bound::Bool(_) | Bound::Variant(..) => false,
        Bound::Ctor(c) => {
            matches!(c.head, Head::Param(_))
                || c.before.iter().chain(&c.after).any(arg_mentions_param)
        }
    }
}

/// What [`substitute`] reads for a parameter: a solve's bindings, or a
/// renaming that builds each fresh parameter where it is read.
pub trait Solution {
    /// The binding of the parameter `name`, if any.
    fn bound(&self, name: &str) -> Option<Cow<'_, Bound>>;
}

impl Solution for HashMap<String, Bound> {
    fn bound(&self, name: &str) -> Option<Cow<'_, Bound>> {
        self.get(name).map(Cow::Borrowed)
    }
}

/// Replaces type, const and constructor parameters in `ty` with their
/// bindings in `subst`. A binding of another kind is left unread: a kind
/// mismatch is the checker's to refuse.
pub fn substitute(ty: &Type, subst: &(impl Solution + ?Sized)) -> Type {
    match ty {
        Type::Param(t) => match subst.bound(t) {
            Some(Cow::Owned(Bound::Type(b))) => b,
            Some(Cow::Borrowed(Bound::Type(b))) => b.clone(),
            _ => ty.clone(),
        },
        Type::App(head, args) => {
            let args = (args.iter()).map(|a| substitute_arg(a, subst)).collect();
            match head {
                Head::Param(f) => match subst.bound(f).as_deref() {
                    Some(Bound::Ctor(c)) => c.apply(args),
                    _ => Type::App(head.clone(), args.into()),
                },
                Head::Intrinsic(k @ (Intrinsic::Int | Intrinsic::UInt)) => match args.as_slice() {
                    [Arg::Const(n)] => Type::sized(*k == Intrinsic::Int, n.clone()),
                    _ => Type::App(head.clone(), args.into()),
                },
                _ => Type::App(head.clone(), args.into()),
            }
        }
        Type::Record(fields) => Type::Record(
            fields
                .iter()
                .map(|f| Field {
                    name: f.name.clone(),
                    ty: substitute(&f.ty, subst),
                    placed: f.placed,
                })
                .collect(),
        ),
        Type::Enum(vs) => Type::Enum(
            vs.iter()
                .map(|v| EnumVariant {
                    name: v.name.clone(),
                    payload: v.payload.iter().map(|p| substitute(p, subst)).collect(),
                })
                .collect(),
        ),
        Type::Union(ms) => Type::Union(ms.iter().map(|m| substitute(m, subst)).collect()),
        Type::Omit(b, k) => Type::Omit(Box::new(substitute(b, subst)), k.clone()),
        Type::Pick(b, k) => Type::Pick(Box::new(substitute(b, subst)), k.clone()),
        Type::Merge(a, b) => Type::Merge(
            Box::new(substitute(a, subst)),
            Box::new(substitute(b, subst)),
        ),
        Type::Partial(b) => Type::Partial(Box::new(substitute(b, subst))),
        Type::Fn(params, ret) => Type::Fn(
            params.iter().map(|p| substitute(p, subst)).collect(),
            Box::new(substitute(ret, subst)),
        ),
        Type::Lazy(inner) => Type::Lazy(Box::new(substitute(inner, subst))),
        // An instance of a type parameter's order that compares another
        // type than the rest is no order: the checker refuses the call
        // ([`crate::order::Order::instance`]).
        Type::Order(o) if o.is_generic() => {
            o.instance(&|t| substitute(t, subst)).unwrap_or(Type::Err)
        }
        Type::Elem(o) => match substitute(o, subst) {
            Type::Order(o) => o.elem().clone(),
            o => Type::Elem(Box::new(o)),
        },
        other => other.clone(),
    }
}

/// [`substitute`] over a type argument.
pub fn substitute_arg(a: &Arg, subst: &(impl Solution + ?Sized)) -> Arg {
    match a {
        Arg::Type(t) => Arg::Type(substitute(t, subst)),
        Arg::Const(n) if !n.mentions_param() => a.clone(),
        // A lone parameter takes a binding of any const kind.
        Arg::Const(n) => match n.as_param().and_then(|p| subst.bound(p)).as_deref() {
            Some(b @ (Bound::Bool(_) | Bound::Variant(..))) => {
                b.arg().expect("a const binding is an argument")
            }
            _ => Arg::Const(n.substitute(&|p| match subst.bound(p).as_deref() {
                Some(Bound::Const(b)) => Some(b.clone()),
                _ => None,
            })),
        },
        Arg::Bool(_) | Arg::Variant(..) => a.clone(),
    }
}

/// Whether the protocol `p` lets its associated type `assoc` be `to`: a type, or a constant of the
/// integer type `p` declares.
///
/// # Errors
///
/// `AssocIsConst` and `AssocIsType` where `to` is the other, `ConstOutOfRange` where the constant
/// does not fit.
pub fn assoc_takes(
    p: &crate::ast::ProtocolDecl,
    assoc: &str,
    to: &Arg,
) -> Result<(), crate::rules::Rule> {
    use crate::rules::rule;
    let size = p.sizes.iter().find(|(a, _)| a == assoc).map(|(_, ty)| ty);
    let (name, protocol) = (assoc, &p.name);
    match (size, to) {
        (Some(ty), Arg::Const(n)) => match n.constant() {
            Some(v) if !crate::ast::Kind::of_type(ty).holds(v) => {
                Err(rule!(ConstOutOfRange, arg = v.to_string(), ty, tp = name))
            }
            _ => Ok(()),
        },
        (Some(ty), _) => Err(rule!(AssocIsConst, name, protocol, ty)),
        (None, Arg::Type(_)) => Ok(()),
        (None, _) => Err(rule!(AssocIsType, name, protocol)),
    }
}

/// The value of the associated constant `name: ty = e` an impl binds: `e`
/// folds to an integer of `ty`, the integer type the protocol declares.
///
/// # Errors
///
/// `AssocConstNotInteger` where `e` folds to no integer or `ty` is no
/// integer type, `ConstOutOfRange` where the integer does not fit `ty`.
pub fn assoc_value(name: &str, ty: &Type, e: &Expr) -> Result<i128, crate::rules::Rule> {
    use crate::rules::rule;
    let kind = crate::ast::Kind::of_type(ty);
    let folded = match crate::consteval::eval(e, &HashMap::new()) {
        Some(crate::consteval::ConstVal::Int(v)) if kind.int_type().is_some() => i128::from(v),
        _ => return Err(rule!(AssocConstNotInteger, name, ty)),
    };
    match kind.holds(folded) {
        true => Ok(folded),
        false => Err(rule!(
            ConstOutOfRange,
            arg = folded.to_string(),
            ty,
            tp = name
        )),
    }
}

/// [`substitute`] over a binding. A constructor parameter bound in `subst`
/// is that binding; it takes one argument, so it has no `before` or `after`.
pub fn substitute_bound(b: &Bound, subst: &HashMap<String, Bound>) -> Bound {
    match b {
        Bound::Type(t) => Bound::Type(substitute(t, subst)),
        Bound::Ctor(c) => match &c.head {
            Head::Param(f) if let Some(Bound::Ctor(to)) = subst.get(f.as_str()) => {
                Bound::Ctor(to.clone())
            }
            _ => Bound::Ctor(Ctor {
                head: c.head.clone(),
                before: c.before.iter().map(|a| substitute_arg(a, subst)).collect(),
                after: c.after.iter().map(|a| substitute_arg(a, subst)).collect(),
            }),
        },
        b => substitute_arg(&b.of_param(), subst).into(),
    }
}

/// The refusal of the closed constant `n` as an argument of `tp`: outside
/// the range of its kind, failing the `where` clause of its refined kind,
/// past `i128`, or dividing by zero. `None` where it fits, or where it
/// still names a parameter.
pub fn const_fault(
    n: &Norm,
    tp: &crate::ast::TypeParam,
    types: &dyn Decls,
) -> Option<crate::rules::Rule> {
    use crate::rules::rule;
    let (kind, ty) = (&tp.kind, tp.kind.int_type()?);
    let refined = (tp.refined.as_ref()).and_then(|r| types.decl(r));
    let tp = &tp.name;
    match n.constant() {
        Some(c) if kind.holds(c) => refined.and_then(|d| clause_fault(c, d)),
        Some(_) => Some(rule!(ConstOutOfRange, arg = n, ty, tp)),
        None if n.overflows() => Some(rule!(ConstOutOfRange, arg = n, ty, tp)),
        None if n.mentions_param() => None,
        None => Some(rule!(ConstDivZero, arg = n)),
    }
}

/// The refusal of the constant `c` as a value of `d`, a refined integer
/// type: its `where` clause is false of `c`, or consteval cannot decide it.
fn clause_fault(c: i128, d: &TypeDecl) -> Option<crate::rules::Rule> {
    use crate::consteval::ConstVal;
    use crate::rules::rule;
    let pred = d.predicate.as_ref()?;
    let cv = ConstVal::Int(i64::try_from(c).ok()?);
    let env = HashMap::from([("value".to_string(), cv.clone())]);
    let (name, said) = (&d.name, crate::checker::pred_summary(pred));
    match crate::consteval::eval(pred, &env).and_then(ConstVal::as_bool) {
        Some(true) => None,
        Some(false) => Some(rule!(ConstFailsPredicate, cv, name, pred = said)),
        None => Some(rule!(ConstUndecided, cv, name, pred = said)),
    }
}

/// The first [`const_fault`] of a constant argument in `ty`, or the vector in
/// it that is none: an instance's type, whose constants a substitution folded.
pub fn type_const_fault(ty: &Type, types: &dyn Decls) -> Option<crate::rules::Rule> {
    let mut fault = None;
    walk_type(ty, &mut |t| {
        fault = (fault.take())
            .or_else(|| use_fault(t, types))
            .or_else(|| crate::limits::within(t, types));
    });
    fault
}

/// Why the application `t` is no type, its arguments read alone.
pub fn use_fault(t: &Type, types: &dyn Decls) -> Option<crate::rules::Rule> {
    let Type::App(head, args) = t else {
        return None;
    };
    let params: &[crate::ast::TypeParam] = match head {
        Head::Intrinsic(k) => k.params(),
        Head::Decl(name) => &types.decl(name)?.type_params,
        Head::Param(_) => return None,
    };
    (params.iter().zip(args))
        .find_map(|(tp, a)| match a {
            Arg::Const(n) => const_fault(n, tp, types),
            _ => None,
        })
        .or_else(|| crate::vector::fault(t, types))
        .or_else(|| crate::limits::fault(t, types))
}

/// `ty` with every renamed-apart parameter (`T'n`) back to its written name
/// ([`crate::ast::written_param`]), or `None` when it holds none.
pub fn written_params(ty: &Type) -> Option<Type> {
    let mut back: HashMap<String, Bound> = HashMap::new();
    let mut note = |n: &str, bound: fn(String) -> Bound| {
        let w = crate::ast::written_param(n);
        if w.len() < n.len() {
            back.insert(n.to_string(), bound(w.to_string()));
        }
    };
    walk_type(ty, &mut |t| match t {
        Type::Param(n) => note(n, |w| Bound::Type(Type::Param(w.into()))),
        Type::App(head, args) => {
            if let Head::Param(n) = head {
                note(n, |w| Bound::Ctor(Ctor::param(w)));
            }
            for a in args {
                if let Arg::Const(c) = a {
                    c.each_param(&mut |n| note(n, |w| Bound::Const(Norm::param(w))));
                }
            }
        }
        _ => {}
    });
    (!back.is_empty()).then(|| substitute(ty, &back))
}

/// The type declarations a helper reads by name. A map reads and records
/// nothing; the checker records each lookup as a read of the body it checks
/// ([`crate::ast::Key`]).
pub trait Decls {
    fn decl(&self, name: &str) -> Option<&TypeDecl>;

    /// The cases of the union of records that `d`, one of these declarations,
    /// is, where the table holds them. Without them a reader builds its own.
    fn joined<'a>(&'a self, d: &'a TypeDecl) -> Option<&'a Cases> {
        d.sum.as_ref()
    }

    /// A declaration `is` holds of.
    fn find_decl(&self, is: &dyn Fn(&TypeDecl) -> bool) -> Option<&TypeDecl>;

    /// Whether the code being read is in `module`: a union it declares there
    /// tells its cases apart ([`other_case`]). A table reads for no module.
    fn within(&self, _module: Option<&str>) -> bool {
        false
    }

    /// Whether the code being read may name the private fields of `d`. A table reads for
    /// no module, so it refuses nothing the checker took.
    fn reads_private(&self, _d: &TypeDecl) -> bool {
        true
    }

    /// Whether an `impl Owned` states the release of `d`.
    fn released(&self, d: &TypeDecl) -> bool {
        d.released
    }

    /// The JSON that an `impl JsonForm` states for `d`.
    fn form<'a>(&'a self, d: &'a TypeDecl) -> Option<&'a std::sync::Arc<crate::ast::Form>> {
        d.form.as_ref()
    }

    /// Notes that [`assignable`] or [`interchangeable`] took a record of type
    /// `from` where a record of type `to` is expected, by width or by an equal
    /// field set. The checker records each pair ([`record_node`]).
    fn coerced(&self, _from: &Type, _to: &Type) {}

    /// Whether a value of `from` may enter an `any protocol`. The
    /// checker answers by the impls and records the entry ([`crate::any`]); a
    /// table answers by the cases the recorded entries gave.
    fn enters(&self, from: &Type, protocol: &str) -> bool {
        self.decl(&crate::any::case_name(from, protocol)).is_some()
    }
}

impl Decls for HashMap<String, TypeDecl> {
    fn decl(&self, name: &str) -> Option<&TypeDecl> {
        self.get(name)
    }

    fn find_decl(&self, is: &dyn Fn(&TypeDecl) -> bool) -> Option<&TypeDecl> {
        self.values().find(|d| is(d))
    }
}

/// A program's declarations, read in order, for a caller that asks seldom.
impl Decls for Vec<TypeDecl> {
    fn decl(&self, name: &str) -> Option<&TypeDecl> {
        self.iter().find(|d| d.name == name)
    }

    fn find_decl(&self, is: &dyn Fn(&TypeDecl) -> bool) -> Option<&TypeDecl> {
        self.iter().find(|d| is(d))
    }
}

/// Declarations by name, borrowed, for a caller that reads them as written and
/// builds nothing of its own ([`decl_index`]).
pub struct Index<'a>(HashMap<&'a str, &'a TypeDecl>);

impl Decls for Index<'_> {
    fn decl(&self, name: &str) -> Option<&TypeDecl> {
        self.0.get(name).copied()
    }

    fn find_decl(&self, is: &dyn Fn(&TypeDecl) -> bool) -> Option<&TypeDecl> {
        self.0.values().copied().find(|d| is(d))
    }
}

impl<T: Decls + ?Sized> Decls for &T {
    fn decl(&self, name: &str) -> Option<&TypeDecl> {
        (**self).decl(name)
    }

    fn joined<'a>(&'a self, d: &'a TypeDecl) -> Option<&'a Cases> {
        (**self).joined(d)
    }

    fn find_decl(&self, is: &dyn Fn(&TypeDecl) -> bool) -> Option<&TypeDecl> {
        (**self).find_decl(is)
    }

    fn within(&self, module: Option<&str>) -> bool {
        (**self).within(module)
    }

    fn reads_private(&self, d: &TypeDecl) -> bool {
        (**self).reads_private(d)
    }

    fn released(&self, d: &TypeDecl) -> bool {
        (**self).released(d)
    }

    fn form<'a>(&'a self, d: &'a TypeDecl) -> Option<&'a std::sync::Arc<crate::ast::Form>> {
        (**self).form(d)
    }

    fn coerced(&self, from: &Type, to: &Type) {
        (**self).coerced(from, to)
    }

    fn enters(&self, from: &Type, protocol: &str) -> bool {
        (**self).enters(from, protocol)
    }
}

/// `types` as code in `module` reads them.
pub struct Read<'a> {
    pub types: &'a dyn Decls,
    pub module: Option<&'a str>,
}

impl Decls for Read<'_> {
    fn decl(&self, name: &str) -> Option<&TypeDecl> {
        self.types.decl(name)
    }

    fn joined<'a>(&'a self, d: &'a TypeDecl) -> Option<&'a Cases> {
        self.types.joined(d)
    }

    fn find_decl(&self, is: &dyn Fn(&TypeDecl) -> bool) -> Option<&TypeDecl> {
        self.types.find_decl(is)
    }

    fn within(&self, module: Option<&str>) -> bool {
        self.module == module
    }

    fn reads_private(&self, d: &TypeDecl) -> bool {
        d.private_to(self.module)
    }

    fn released(&self, d: &TypeDecl) -> bool {
        self.types.released(d)
    }

    fn form<'a>(&'a self, d: &'a TypeDecl) -> Option<&'a std::sync::Arc<crate::ast::Form>> {
        self.types.form(d)
    }

    fn coerced(&self, from: &Type, to: &Type) {
        self.types.coerced(from, to)
    }

    fn enters(&self, from: &Type, protocol: &str) -> bool {
        self.types.enters(from, protocol)
    }
}

/// The constructor `ty` applies and its arguments, as written: an
/// application's own, or a sum's (`Option<T>` is an enum). `None` for any
/// other type.
pub fn applied(ty: &Type) -> Option<(Head, Vec<Arg>)> {
    match ty {
        Type::App(h, args) => Some((h.clone(), args.to_vec())),
        Type::Enum(vs) => {
            let s = crate::sums::of_variants(vs)?;
            let args = s.args(vs).map(|t| Arg::Type(t.clone()));
            Some((Head::Decl(s.name.into()), args.collect()))
        }
        _ => None,
    }
}

/// The constructor a value of `ty` carries and its arguments: [`applied`]
/// after a name resolves to its declaration's base. `None` for a record
/// shape, a scalar, a parameter or a function type.
pub fn head_of(ty: &Type, types: &dyn Decls) -> Option<(Head, Vec<Arg>)> {
    let mut ty = ty;
    for _ in 0..MAX_DEPTH {
        match ty {
            Type::Named(n) => ty = &types.decl(n)?.base,
            _ => return applied(ty),
        }
    }
    None
}

/// The hole an impl head writes for its constructor's open argument:
/// `impl Mappable for Result<_, E>`.
pub const HOLE: &str = "_";

/// How many holes `ty` writes, at any depth.
pub fn holes(ty: &Type) -> usize {
    let mut n = 0;
    walk_type(ty, &mut |t| n += usize::from(is_hole(t)));
    n
}

/// Whether `ty` is the hole of a constructor impl's head.
pub fn is_hole(ty: &Type) -> bool {
    matches!(ty, Type::Named(h) if h == HOLE)
}

/// The node record type `ty` is in the coercion graph [`Decls::coerced`]
/// feeds: a declaration by its name, an anonymous record by its field names,
/// sorted. `None` for a type that names no record.
pub fn record_node(ty: &Type) -> Option<Cow<'_, str>> {
    match ty {
        Type::Named(n) | Type::App(Head::Decl(n), _) => Some(Cow::Borrowed(n)),
        Type::Record(fs) => {
            let mut names: Vec<&str> = fs.iter().map(|f| f.name.as_str()).collect();
            names.sort_unstable();
            Some(Cow::Owned(format!("{{{}}}", names.join(","))))
        }
        _ => None,
    }
}

/// What [`reaches`] does at one type: answer, or look at its parts.
pub enum Reach {
    Yes,
    /// No, and the parts are not looked at.
    No,
    Parts,
}

/// Whether any part of `ty` answers [`Reach::Yes`]. A named type is read
/// through its type arguments and its declaration; each declaration head
/// is entered once, so a recursive type terminates. A `fn` type is never
/// descended: `at` decides at it.
pub fn reaches(ty: &Type, types: &dyn Decls, at: &dyn Fn(&Type) -> Reach) -> bool {
    fn go<'t>(
        ty: &'t Type,
        types: &'t dyn Decls,
        at: &dyn Fn(&Type) -> Reach,
        seen: &mut Vec<&'t str>,
    ) -> bool {
        match at(ty) {
            Reach::Yes => return true,
            Reach::No => return false,
            Reach::Parts => {}
        }
        match ty {
            Type::Named(n) | Type::App(Head::Decl(n), _) => {
                let args: &[Arg] = match ty {
                    Type::App(_, a) => a,
                    _ => &[],
                };
                args.iter()
                    .filter_map(Arg::ty)
                    .any(|a| go(a, types, at, seen))
                    || (!seen.contains(&n.as_str())
                        && types.decl(n).is_some_and(|d| {
                            // Kept past the walk: a second way in has the same answer.
                            // One allocation holds the declarations most types reach.
                            if seen.capacity() == 0 {
                                seen.reserve(32);
                            }
                            seen.push(n);
                            go(&d.base, types, at, seen)
                        }))
            }
            Type::Fn(..) => false,
            _ => ty.children().any(|c| go(c, types, at, seen)),
        }
    }
    go(ty, types, at, &mut Vec::new())
}

/// Whether `ty` holds a function value anywhere, for the positions one may not take.
pub fn contains_fn(ty: &Type, types: &dyn Decls) -> bool {
    reaches(ty, types, &|t| match t {
        // A `lazy T` field is a function value.
        Type::Fn(..) | Type::Lazy(_) => Reach::Yes,
        // A `Stream<T>`'s element is not looked at, unlike the other
        // walks. Looking would refuse programs that check today.
        Type::App(Head::Intrinsic(Intrinsic::Stream), _) => Reach::No,
        _ => Reach::Parts,
    })
}

/// Whether `ty` contains a `Task<T>` anywhere, through named types and type
/// arguments. A `fn` type holds none.
pub fn contains_task(ty: &Type, types: &dyn Decls) -> bool {
    reaches(ty, types, &|t| match t {
        Type::App(Head::Intrinsic(Intrinsic::Task), _) => Reach::Yes,
        Type::Fn(_, _) => Reach::No,
        _ => Reach::Parts,
    })
}

/// A program's type declarations by name, cloned. A pass that has an
/// [`crate::declared::Owned`] should use its copy.
pub fn decl_map(p: &crate::ast::Program) -> HashMap<String, TypeDecl> {
    let _pp = crate::prof::phase("types::decl_map");
    let mut table: HashMap<String, TypeDecl> = (p.type_decls.iter())
        .map(|t| (t.name.clone(), t.clone()))
        .collect();
    if p.type_decls
        .iter()
        .any(|d| matches!(d.base, Type::Union(_)))
    {
        let of = decl_index(&p.type_decls);
        for d in table.values_mut() {
            d.sum = joined_cases(d, &of);
        }
    }
    for i in &p.impls {
        if i.protocol != crate::prelude::Role::Owned.name() {
            continue;
        }
        if let Some(d) = type_key(&i.ty).and_then(|k| table.get_mut(&*k)) {
            d.released = true;
        }
    }
    for (name, form) in forms(p) {
        if let Some(d) = table.get_mut(&name) {
            d.form = Some(form);
        }
    }
    table
}

/// The JSON form of each declaration that an impl of `JsonForm` in `p` states one for, by the
/// declaration's name.
pub fn forms(p: &crate::ast::Program) -> HashMap<String, std::sync::Arc<crate::ast::Form>> {
    let Some(protocol) = p.protocols.iter().find(|p| p.json) else {
        return HashMap::new();
    };
    let of = |i: &crate::ast::ImplBlock| {
        let (key, form) = (type_key(&i.ty)?, i.assoc.iter().find_map(|(_, t)| t.ty())?);
        let member = |m: &str| impl_method_name(&protocol.name, &key, m);
        let form = crate::ast::Form {
            head: i.ty.clone(),
            form: form.clone(),
            to: member("toForm"),
            of: member("ofForm"),
        };
        Some((key.to_string(), std::sync::Arc::new(form)))
    };
    let impls = p.impls.iter().filter(|i| i.protocol == protocol.name);
    impls.filter_map(of).collect()
}

/// What the name `ty` is declared as, one step, unless that is a union.
fn under(ty: &Type, types: &dyn Decls) -> Option<Type> {
    let d = types.decl(decl_name(ty)?)?;
    (d.sum.is_none() && d.members.is_empty()).then(|| based(ty, types, |_| true))?
}

/// The impl that states the JSON of `ty` or of the type it is another name of, and the
/// type that stands for it there. A type with a rule of its own has none: its rule is
/// asked of the value.
pub fn form_of(ty: &Type, types: &dyn Decls) -> Option<(std::sync::Arc<crate::ast::Form>, Type)> {
    let mut ty = ty.clone();
    for _ in 0..MAX_DEPTH {
        if ty.is_string() {
            return None;
        }
        let d = types.decl(decl_name(&ty)?)?;
        if let Some(f) = types.form(d) {
            let mut solved = HashMap::new();
            solve_param(&f.head, &ty, &mut solved);
            return Some((f.clone(), substitute(&f.form, &solved)));
        }
        if d.predicate.is_some() {
            return None;
        }
        ty = under(&ty, types)?;
    }
    None
}

/// The declaration whose private field JSON would read or write for a value of `ty`, by
/// that name or as another name of it. `None` where the code being read may name each.
pub fn hides<'a>(ty: &Type, types: &'a dyn Decls) -> Option<&'a TypeDecl> {
    let mut ty = ty.clone();
    for _ in 0..MAX_DEPTH {
        if ty.is_string() {
            return None;
        }
        let d = types.decl(decl_name(&ty)?)?;
        if types.form(d).is_some() {
            return None;
        }
        if d.first_private_field().is_some() && !types.reads_private(d) {
            return Some(d);
        }
        ty = under(&ty, types)?;
    }
    None
}

/// The cases of the union of records `d` declares, for a table to hold
/// ([`Decls::joined`]).
pub fn joined_cases(d: &TypeDecl, types: &dyn Decls) -> Option<Cases> {
    if !matches!(d.base, Type::Union(_)) {
        return None;
    }
    let members = cases(&d.base, types)?.into_owned();
    let sum = sum_of_cases(&members, types);
    Some(Cases { members, sum })
}

/// The [`Index`] of `decls`.
pub fn decl_index(decls: &[TypeDecl]) -> Index<'_> {
    Index(decls.iter().map(|d| (d.name.as_str(), d)).collect())
}

/// The members of `ty` if it is a union: a [`Type::Union`], or the name of a
/// declaration of one ([`TypeDecl::members`]), or of an alias
/// `type Open = Port | Age` that `ctor::name_unions` has not made one yet.
pub fn union_of<'a>(ty: &'a Type, types: &'a dyn Decls) -> Option<&'a [Type]> {
    match ty {
        Type::Union(ms) => Some(ms),
        Type::Named(n) => match types.decl(n)? {
            d if !d.members.is_empty() => Some(&d.members),
            TypeDecl {
                proved: false,
                written: None,
                base: Type::Union(ms),
                predicate: None,
                ..
            } => Some(ms),
            _ => None,
        },
        _ => None,
    }
}

/// Whether `ty` is a union no refinement stands for, as one of records is, or
/// an instance of a declaration of one.
pub fn is_union(ty: &Type, types: &dyn Decls) -> bool {
    let union = |t: &Type| matches!(t, Type::Union(_));
    union(ty)
        || decl_name(ty)
            .and_then(|n| types.decl(n))
            .is_some_and(|d| union(&d.base))
}

/// The name of the declaration `ty` is an instance of.
pub fn decl_name(ty: &Type) -> Option<&str> {
    match ty {
        Type::Named(n) | Type::App(Head::Decl(n), _) => Some(n),
        _ => None,
    }
}

/// Whether `ty` names a declaration with a `where` rule, at any type arguments.
pub fn ruled(ty: &Type, types: &dyn Decls) -> bool {
    (decl_name(ty).and_then(|n| types.decl(n))).is_some_and(|d| d.predicate.is_some())
}

/// The name [`decl_name`]'s declaration has in its own module.
pub fn written_name<'a>(ty: &'a Type, types: &'a dyn Decls) -> Option<&'a str> {
    let n = decl_name(ty)?;
    Some(types.decl(n).map_or(n, TypeDecl::written))
}

/// The base of the declaration `ty` names, under its type arguments, where
/// `wanted` answers for the base as declared.
pub fn based(ty: &Type, types: &dyn Decls, wanted: impl Fn(&Type) -> bool) -> Option<Type> {
    let d = types.decl(decl_name(ty)?).filter(|d| wanted(&d.base))?;
    let Type::App(_, args) = ty else {
        return Some(d.base.clone());
    };
    Some(substitute(&d.base, &solved(d, args)))
}

/// The parameters of `d` at `args`.
fn solved(d: &TypeDecl, args: &[Arg]) -> HashMap<String, Bound> {
    (d.type_params.iter())
        .map(|tp| tp.name.clone())
        .zip(args.iter().cloned().map(Bound::from))
        .collect()
}

/// The declaration `ty` names, at its type arguments: `List<Int64>` as a
/// declaration of that name with no parameter.
pub fn instance<'a>(ty: &Type, types: &'a dyn Decls) -> Option<Cow<'a, TypeDecl>> {
    let d = types.decl(decl_name(ty)?)?;
    Some(match ty {
        Type::App(..) => Cow::Owned(TypeDecl {
            name: ty.to_string(),
            type_params: Vec::new(),
            type_bounds: Default::default(),
            base: based(ty, types, |_| true)?,
            sum: None,
            limit: None,
            released: false,
            form: form_of(ty, types).map(|(f, form)| {
                std::sync::Arc::new(crate::ast::Form {
                    head: ty.clone(),
                    form,
                    ..(*f).clone()
                })
            }),
            library: None,
            ..d.clone()
        }),
        _ => Cow::Borrowed(d),
    })
}

/// The members of a union of declared records, ordered by name: the cases a
/// value of `ty` is one of, each told from the others by its declaration's
/// name. A union inside it gives its own members, and an alias the record it
/// names. `None` for any other type, and where two members share a name,
/// `Some<Int64> | Some<String>`, or one is no declared record.
pub fn cases<'a>(ty: &'a Type, types: &'a dyn Decls) -> Option<Cow<'a, [Type]>> {
    if let Some(d) = decl_name(ty).and_then(|n| types.decl(n)) {
        if !matches!(d.base, Type::Union(_)) {
            return None;
        }
        if let Some(c) = types.joined(d) {
            return Some(match ty {
                Type::App(_, args) => {
                    let solved = solved(d, args);
                    let at = |m: &Type| substitute(m, &solved);
                    Cow::Owned(c.members.iter().map(at).collect())
                }
                _ => Cow::Borrowed(&c.members),
            });
        }
    }
    let mut out = written_cases(ty, types)?;
    // The cases of an `any P` stay in the order they were added, so one more case moves no
    // case a held value has.
    if !(out.iter().filter_map(decl_name)).any(crate::any::is_case) {
        out.sort_by(|a, b| decl_name(a).cmp(&decl_name(b)));
    }
    let distinct = (out.windows(2)).all(|w| decl_name(&w[0]) != decl_name(&w[1]));
    distinct.then_some(Cow::Owned(out))
}

/// The first type under the union `ty` that `is` answers true of: a member, or a union or an
/// alias on the way to one, which [`written_cases`] leaves out.
pub fn under_union(ty: &Type, types: &dyn Decls, is: &dyn Fn(&Type) -> bool) -> Option<Type> {
    fn go(ty: &Type, types: &dyn Decls, is: &dyn Fn(&Type) -> bool, depth: usize) -> Option<Type> {
        let inside = |t: &Type| matches!(t, Type::Union(_) | Type::Named(_) | Type::App(..));
        let base = match ty {
            Type::Union(_) => ty.clone(),
            _ => based(ty, types, inside).filter(|_| depth < MAX_DEPTH)?,
        };
        let parts = match base {
            Type::Union(ms) => ms,
            alias => vec![alias],
        };
        (parts.into_iter()).find_map(|m| match is(&m) {
            true => Some(m),
            false => go(&m, types, is, depth + 1),
        })
    }
    go(ty, types, is, 0)
}

/// [`cases`] in the order they are written, which a derived member counts
/// them in: `Low | High` derives an order with `Low` first.
pub fn written_cases(ty: &Type, types: &dyn Decls) -> Option<Vec<Type>> {
    fn enter(ms: Vec<Type>, types: &dyn Decls, depth: usize, out: &mut Vec<Type>) -> Option<()> {
        for mut m in ms {
            // Past `MAX_DEPTH` an alias cycle is the only way down.
            if depth > MAX_DEPTH {
                return None;
            }
            let inside = |t: &Type| matches!(t, Type::Union(_) | Type::Named(_) | Type::App(..));
            match based(&m, types, inside) {
                Some(Type::Union(ms)) => enter(ms, types, depth + 1, out)?,
                Some(alias) => enter(vec![alias], types, depth + 1, out)?,
                None => {
                    if let Type::Union(ms) = &mut m {
                        enter(std::mem::take(ms), types, depth + 1, out)?;
                        continue;
                    }
                    decl_name(&m)?;
                    record_fields(&m, types)?;
                    if !out.contains(&m) {
                        out.push(m);
                    }
                }
            }
        }
        Some(())
    }
    let ms = match ty {
        Type::Union(ms) => ms.clone(),
        _ => match based(ty, types, |t| matches!(t, Type::Union(_)))? {
            Type::Union(ms) => ms,
            _ => return None,
        },
    };
    let mut out = Vec::with_capacity(ms.len());
    enter(ms, types, 0, &mut out)?;
    Some(out)
}

/// The sum whose variants are the union members `ms`, each carrying the
/// fields it stores.
pub fn sum_of_cases(ms: &[Type], types: &dyn Decls) -> Type {
    let variant = |m: &Type| EnumVariant {
        name: decl_name(m).unwrap_or_default().to_string(),
        payload: (record_fields(m, types).iter().flat_map(|fs| fs.iter()))
            .filter(|f| !one_value(&f.ty, types))
            .map(|f| f.ty.clone())
            .collect(),
    };
    Type::Enum(ms.iter().map(variant).collect())
}

/// Whether `ty` is a tuple, or a name for one.
pub fn is_tuple(ty: &Type, types: &dyn Decls) -> bool {
    record_fields(ty, types).is_some_and(|fs| positional(&fs))
}

/// The tuple a slot of the parameters `ptys` passes where it is their one and has a
/// part for each of `params`, whose names the answer lists.
pub fn takes_parts<'t>(
    params: &[LambdaParam],
    ptys: &'t [Type],
    types: &dyn Decls,
) -> Option<(&'t Type, String)> {
    let [ty] = ptys else { return None };
    let parts = record_fields(ty, types).filter(|fs| positional(fs))?;
    let names: Vec<&str> = params.iter().map(|p| p.name.as_str()).collect();
    (parts.len() == names.len()).then(|| (ty, names.join(", ")))
}

/// What a `match` on a value of `ty` tells apart: the variants of a sum, or of a
/// tuple or a declared record its one case. Any other type is itself.
pub fn matched(ty: &Type, types: &dyn Decls) -> Type {
    match resolve(ty, types) {
        Type::Record(fs) if positional(&fs) => Type::Enum(vec![EnumVariant {
            name: decl_name(ty).unwrap_or(TUPLE).to_string(),
            payload: fs.into_iter().map(|f| f.ty).collect(),
        }]),
        Type::Record(_) if decl_name(ty).is_some() => sum_of_cases(std::slice::from_ref(ty), types),
        t => t,
    }
}

/// The one type among `unions` that lists the record `recv`, at the arguments
/// that make it the member. `None` where two do.
pub fn one_union<'t>(
    recv: &Type,
    unions: impl Iterator<Item = &'t Type>,
    decls: &dyn Decls,
) -> Option<Type> {
    let name = decl_name(recv)?;
    let mut found = None;
    for u in unions.filter(|u| is_union(u, decls)) {
        // An impl of a constructor, `Mappable for Option<_>`, is of every
        // instance, so the parameters stand for its arguments.
        let whole = decl_name(u).and_then(|n| decls.decl(n)).map(|d| {
            let args: Vec<Arg> = d
                .type_params
                .iter()
                .filter_map(|p| p.bound().arg())
                .collect();
            match args.is_empty() {
                true => Type::Named(d.name.as_str().into()),
                false => Type::App(Head::Decl(d.name.as_str().into()), args.into()),
            }
        });
        let u = whole.as_ref().unwrap_or(u);
        let Some(member) = case_named(u, name, decls) else {
            continue;
        };
        let mut subst = HashMap::new();
        solve_param(&member, recv, &mut subst);
        let u = substitute(u, &subst);
        if case_named(&u, name, decls).as_ref() != Some(recv) || mentions_param(&u) {
            continue;
        }
        if found.replace(u.clone()).is_some_and(|f| f != u) {
            return None;
        }
    }
    found
}

/// The member of the union `ty` that the declaration `name` is.
pub fn case_named(ty: &Type, name: &str, types: &dyn Decls) -> Option<Type> {
    (cases(ty, types)?.iter())
        .find(|m| decl_name(m) == Some(name))
        .cloned()
}

/// Whether `ty` is a literal type, whose one value a record need not store.
pub fn one_value(ty: &Type, types: &dyn Decls) -> bool {
    only_value(ty, types).is_some()
}

/// The one value of the literal type `ty`.
pub fn only_value(ty: &Type, types: &dyn Decls) -> Option<Literal> {
    let mut ls = match ty {
        Type::Literal(l) => return Some((**l).clone()),
        Type::Named(n) => {
            let d = types.decl(n)?;
            predicate_literals(d.predicate.as_ref()?, &d.base)?
        }
        _ => return None,
    };
    ls.pop().filter(|_| ls.is_empty())
}

/// The field that tells the union members `ms` apart by its value: each has it
/// at a literal type of one base, and no two hold the same literal. The first
/// such field, as the first member declares them.
pub fn tag_field(ms: &[Type], types: &dyn Decls) -> Option<String> {
    let value = |m: &Type, name: &str| {
        let fs = record_fields(m, types)?;
        only_value(&fs.iter().find(|f| f.name == name)?.ty, types)
    };
    let tells = |name: &str| {
        let Some(ls) = ms
            .iter()
            .map(|m| value(m, name))
            .collect::<Option<Vec<_>>>()
        else {
            return false;
        };
        (ls.iter().enumerate()).all(|(i, l)| l.ty() == ls[0].ty() && !ls[..i].contains(l))
    };
    let first = record_fields(ms.first()?, types)?;
    (first.iter().map(|f| &f.name)).find(|n| tells(n)).cloned()
}

/// The fields a value of the union member `m` stores, in order: each whose
/// type has more than one value. A tuple's pattern writes every part.
pub fn case_fields(m: &Type, types: &dyn Decls) -> Vec<Field> {
    let fields = record_fields(m, types);
    let all = fields.as_deref().is_some_and(positional);
    (fields.iter().flat_map(|fs| fs.iter()))
        .filter(|f| all || !one_value(&f.ty, types))
        .cloned()
        .collect()
}

/// Where a value of the union member `m` stores its field `name` among
/// [`case_fields`]; `None` where it has no such field or does not store it.
pub fn stored_at(m: &Type, name: &str, types: &dyn Decls) -> Option<usize> {
    (record_fields(m, types)?.iter())
        .filter(|f| !one_value(&f.ty, types))
        .position(|f| f.name == name)
}

/// Why a list of types forms no union ([`canonical_union`]).
#[derive(Debug)]
pub enum UnionFault {
    /// A member that is neither a validated scalar type that takes no type
    /// parameter, nor a union of them, nor the base.
    Member(Type),
    /// Two members over different bases: each member, then its base.
    Bases(Type, Type, Type, Type),
}

/// The union of `ms`: each member a validated scalar type that takes no type
/// parameter, listed once, in source order, with a union's members in its
/// place. A member equal to the base absorbs the rest, so `Port | Int64` is
/// `Int64`. Both a written union and `Checker::union`'s join state it here.
pub fn canonical_union(ms: &[Type], types: &dyn Decls) -> Result<Type, UnionFault> {
    // Each level enters a union's members; past `MAX_DEPTH` an alias cycle
    // (`type A = B | Port`, `type B = A | Age`) is the only way down.
    fn flat(
        ms: &[Type],
        types: &dyn Decls,
        depth: usize,
        out: &mut Vec<Type>,
    ) -> Result<(), UnionFault> {
        for m in ms {
            match union_of(m, types) {
                Some(_) if depth > MAX_DEPTH => return Err(UnionFault::Member(m.clone())),
                Some(inner) => flat(inner, types, depth + 1, out)?,
                None => out.push(m.clone()),
            }
        }
        Ok(())
    }
    if let Some(ms) = cases(&Type::Union(ms.to_vec()), types) {
        return Ok(Type::Union(ms.into_owned()));
    }
    let mut flattened = Vec::new();
    flat(ms, types, 0, &mut flattened)?;
    let mut members: Vec<Type> = Vec::new();
    let mut first: Option<(Type, Type)> = None;
    let mut absorbed = false;
    for m in flattened {
        let rule = match &m {
            Type::Named(n) | Type::App(Head::Decl(n), _) => {
                types.decl(n).filter(|d| d.predicate.is_some())
            }
            _ => None,
        };
        let base = resolve(&m, types);
        // A literal still here is one no type holds.
        if matches!(m, Type::Literal(_))
            || !base.is_scalar()
            || rule.is_some_and(|d| !d.type_params.is_empty())
        {
            return Err(UnionFault::Member(m));
        }
        match &first {
            Some((f, fb)) if *fb != base => {
                return Err(UnionFault::Bases(f.clone(), fb.clone(), m, base))
            }
            Some(_) => {}
            None => first = Some((m.clone(), base)),
        }
        absorbed |= rule.is_none();
        if rule.is_some() && !members.contains(&m) {
            members.push(m);
        }
    }
    Ok(match (absorbed, first) {
        (true, Some((_, base))) => base,
        _ => Type::Union(members),
    })
}

/// `ty` with each union inside it replaced by its base, so no pass after the
/// checker meets a type no declaration names.
pub fn decay_unions(ty: &mut Type, types: &dyn Decls) {
    // Most types hold none, and a walk that may write copies what a type shares.
    let mut any = false;
    walk_type(ty, &mut |t| any |= matches!(t, Type::Union(_)));
    if !any {
        return;
    }
    walk_type_mut(ty, &mut |t| {
        if matches!(t, Type::Union(_)) && cases(t, types).is_none() {
            *t = resolve(t, types);
        }
    });
}

/// Whether a value of type `from` can be used where `to` is expected, without
/// validation. A validated type decays to its base (an `Age` is an `Int64`);
/// the reverse needs [`coercible`]. A record with more fields fits at the top
/// of the value only; below it, see [`interchangeable`].
pub fn assignable(from: &Type, to: &Type, types: &dyn Decls) -> bool {
    assignable_d(from, to, true, 0, types)
}

/// [`assignable`] without width at the top: every record in `from` has the
/// same field set as its place in `to`. A record inside an array, a sum, a
/// map, a function type or another record is read in place, so a wider one
/// would need a hidden copy of every element.
pub fn interchangeable(from: &Type, to: &Type, types: &dyn Decls) -> bool {
    assignable_d(from, to, false, 0, types)
}

/// Whether `from` fits `to` where either is a union of records, `None` where
/// neither is. A record fits a union with a member of its name; at the top of a
/// value only, since the union stores it beside its tag. A union fits another
/// with each of its cases, and inside a value the two have the same ones.
fn joins_cases(
    from: &Type,
    to: &Type,
    width: bool,
    depth: usize,
    types: &dyn Decls,
) -> Option<bool> {
    let (fs, ts) = (cases(from, types), cases(to, types));
    if fs.is_none() && ts.is_none() {
        return None;
    }
    let Some(ts) = ts else { return Some(false) };
    let fs = match fs {
        Some(fs) => fs,
        None if width => Cow::Borrowed(std::slice::from_ref(from)),
        None => return Some(false),
    };
    let fits = |m: &Type| {
        let named = ts.iter().find(|t| decl_name(t) == decl_name(m));
        named.is_some_and(|t| assignable_d(m, t, false, depth + 1, types))
    };
    Some((width || fs.len() == ts.len()) && fs.iter().all(fits))
}

/// The union that the module of `a` or of `b`, or the one being read
/// ([`Decls::within`]), declares with both of these records as cases. Each is told from the other by its name, so neither is
/// read as the other by the fields it has: `Dot`, with none, would take any
/// case and drop what it holds.
///
/// A union declared elsewhere does not count: what a module means would then
/// depend on what the rest of the program imports.
pub fn other_case<'d>(a: &Type, b: &Type, types: &'d dyn Decls) -> Option<&'d TypeDecl> {
    let (a, b) = (decl_name(a)?, decl_name(b)?);
    if a == b {
        return None;
    }
    let homes = [&types.decl(a)?.module, &types.decl(b)?.module];
    let holds = |cs: &[Type], n: &str| cs.iter().any(|c| decl_name(c) == Some(n));
    types.find_decl(&|d| {
        matches!(d.base, Type::Union(_))
            && (homes.contains(&&d.module) || types.within(d.module.as_deref()))
            && lists(&d.base, a, types, 0)
            && lists(&d.base, b, types, 0)
            && cases(&d.base, types).is_some_and(|cs| holds(&cs, a) && holds(&cs, b))
    })
}

/// Whether the union `ty`, or a union or an alias inside it, names `n`: what
/// asks before [`cases`] builds the members.
fn lists(ty: &Type, n: &str, types: &dyn Decls, depth: usize) -> bool {
    match ty {
        Type::Union(ms) => ms.iter().any(|m| lists(m, n, types, depth)),
        _ => decl_name(ty).is_some_and(|d| {
            let base = || types.decl(d).filter(|_| depth < MAX_DEPTH);
            d == n || base().is_some_and(|d| lists(&d.base, n, types, depth + 1))
        }),
    }
}

/// Whether the shape of two record types says too little for one to stand for the other:
/// the code being read may not build `to`, or may not read what `to` takes of `from`; or
/// one declares its release, which the other would skip or run for a value it is not of.
fn shut(from: &Type, to: &Type, types: &dyn Decls) -> bool {
    let (f, t) = (decl_name(from), decl_name(to));
    if f == t {
        return false;
    }
    let of = |n: Option<&str>| {
        (n.and_then(|n| types.decl(n))).filter(|d| matches!(d.base, Type::Record(_)))
    };
    let (f, t) = (of(f), of(t));
    let owns = |d: Option<&TypeDecl>| d.is_some_and(|d| types.released(d) || d.library.is_some());
    if owns(f) || owns(t) {
        return true;
    }
    let hides = |d: &&TypeDecl| d.first_private_field().is_some() && !types.reads_private(d);
    if t.is_some_and(|t| hides(&t)) {
        return true;
    }
    f.filter(hides)
        .is_some_and(|f| match &*resolved(to, types) {
            Type::Record(fields) => fields.iter().any(|x| f.private_field(&x.name)),
            _ => false,
        })
}

const MAX_ASSIGNABLE_DEPTH: usize = 64;

/// [`assignable`] with its descent depth, and `width` true at the top of a
/// value only. Comparing two recursive records (`NodeA`, `NodeB`) field by
/// field never ends, so past the cap the answer is "not assignable": a type
/// error instead of a stack overflow.
fn assignable_d(from: &Type, to: &Type, width: bool, depth: usize, types: &dyn Decls) -> bool {
    if depth > MAX_ASSIGNABLE_DEPTH {
        return false;
    }
    if from == to {
        return true;
    }
    // A `Bool` is a claim: that it is `true`.
    if width && *from == Type::Bool && *to == Type::PROP {
        return true;
    }
    // `Err` is a recovered failure; it fits anything so it causes no second
    // diagnostic.
    if matches!(from, Type::Err) || matches!(to, Type::Err) {
        return true;
    }
    // `Never` is the bottom type, in one direction only.
    if matches!(from, Type::Never) {
        return true;
    }
    // A case of it, which only its own members build, joins it as any union's does.
    if let Some(p) = crate::any::of(to).filter(|_| crate::any::held(from, types).is_none()) {
        return width && types.enters(from, p);
    }
    // Only the protocol's members read it.
    if crate::any::of(from).is_some() {
        return false;
    }
    if is_union(from, types) || is_union(to, types) {
        if let Some(fits) = joins_cases(from, to, width, depth, types) {
            return fits;
        }
    }
    // A union fits where each member fits, and a type fits a union where it
    // fits one member.
    if let Some(ms) = union_of(from, types) {
        return ms
            .iter()
            .all(|m| assignable_d(m, to, width, depth + 1, types));
    }
    if let Some(ms) = union_of(to, types) {
        return ms
            .iter()
            .any(|m| assignable_d(from, m, width, depth + 1, types));
    }
    // A `lazy T` field takes what a `fn() -> T` field takes; only the read
    // hides the thunk.
    if let Type::Lazy(t) = to {
        return assignable_d(
            from,
            &Type::Fn(Vec::new(), t.clone()),
            width,
            depth + 1,
            types,
        );
    }
    if let Type::Lazy(t) = from {
        return assignable_d(
            &Type::Fn(Vec::new(), t.clone()),
            to,
            width,
            depth + 1,
            types,
        );
    }
    // An alias with no `where` is interchangeable with what it names.
    if let Some(base) = aliased(to, types) {
        return assignable_d(from, &base, width, depth + 1, types);
    }
    if let Some(base) = aliased(from, types) {
        return assignable_d(&base, to, width, depth + 1, types);
    }
    if shut(from, to, types) {
        return false;
    }
    // A named type decays to its base scalar, and a refinement to its base.
    if let Type::Named(n) = from {
        if matches!(to, Type::Int | Type::Bool) || to.is_string() {
            return &resolve(from, types) == to;
        }
        if let Some(d) = types.decl(n).filter(|d| d.predicate.is_some()) {
            return assignable_d(&d.base, to, width, depth + 1, types);
        }
    }
    // A type argument counts where no field mentions it: a `Handle<Order>` is
    // no `Handle<Person>`. A field that mentions one already demands this.
    if let (Type::App(n, aa), Type::App(m, bb)) = (from, to) {
        let fits = |(a, b): (&Arg, &Arg)| match (a, b) {
            (Arg::Type(a), Arg::Type(b)) => assignable_d(a, b, false, depth + 1, types),
            (a, b) => a == b,
        };
        if n == m && !aa.iter().zip(bb).all(fits) {
            return false;
        }
    }
    // Covariant: values are immutable.
    if let (Some(a), Some(b)) = (option_payload(from), option_payload(to)) {
        return assignable_d(a, b, false, depth + 1, types);
    }
    if let (Some((a, e1)), Some((b, e2))) = (result_payloads(from), result_payloads(to)) {
        return assignable_d(a, b, false, depth + 1, types)
            && assignable_d(e1, e2, false, depth + 1, types);
    }
    if let (Some((ka, va)), Some((kb, vb))) = (from.map_of(), to.map_of()) {
        return assignable_d(ka, kb, false, depth + 1, types)
            && assignable_d(va, vb, false, depth + 1, types);
    }
    if let (Some(a), Some(b)) = (from.array_of(), to.array_of()) {
        return assignable_d(a, b, false, depth + 1, types);
    }
    // Invariant in the capacity `N`.
    if let (Some((Intrinsic::BoundedArray, a, na)), Some((Intrinsic::BoundedArray, b, nb))) =
        (from.as_inline(), to.as_inline())
    {
        return na == nb && assignable_d(a, b, false, depth + 1, types);
    }
    if let (Some((a, na)), Some((b, nb))) = (crate::vector::of(from), crate::vector::of(to)) {
        return na == nb && assignable_d(a, b, false, depth + 1, types);
    }
    // A type with a rule admits only itself, a generic one at arguments that fit.
    if ruled(to, types) {
        return decl_name(from) == decl_name(to);
    }
    // Width subtyping: every field `to` needs, with an assignable type, and
    // no other field below the top. A tuple is its parts, all of them.
    if let (Type::Record(ff), Type::Record(tf)) = (&resolve(from, types), &resolve(to, types)) {
        // Its fields stand in another order, so only the same fields in that order fit.
        if crate::foreign::is_placed(ff) || crate::foreign::is_placed(tf) {
            return ff == tf;
        }
        let fits = (width && !positional(ff) || ff.len() == tf.len())
            && tf.iter().all(|need| {
                ff.iter().any(|have| {
                    have.name == need.name
                        && assignable_d(&have.ty, &need.ty, false, depth + 1, types)
                })
            })
            && other_case(from, to, types).is_none();
        if fits {
            types.coerced(from, to);
        }
        return fits;
    }
    false
}

/// Whether `from` may flow into `to` at a value boundary: [`assignable`], or a
/// value of a predicated type's base, which the boundary then validates
/// (`Checker::prove_coercion` at compile time, else a runtime trap). Top level
/// only: a payload inside `Option`, `Result` or `Array` does not coerce.
pub fn coercible(from: &Type, to: &Type, types: &dyn Decls) -> bool {
    if assignable(from, to, types) {
        return true;
    }
    if let Some(d) = decl_name(to).and_then(|n| types.decl(n)) {
        if shut(from, to, types) {
            return false;
        }
        // No build checks a rule `proved` marks ([`TypeDecl::proved`]).
        if d.predicate.is_some() && !d.proved {
            return assignable(from, &resolved(to, types), types);
        }
    }
    false
}

/// Deep-normalizes a stored-fn signature so structurally identical
/// spellings (an alias, a validated scalar, transformer sugar) register and
/// dispatch as one synthesized enum. It decides which constructions a dispatcher
/// covers; a second grouping would leave a dispatcher missing a variant.
///
/// A type that refers to itself is written out once, and its name stands where it
/// comes again.
pub fn normalize_fn_sig(t: &Type, types: &HashMap<String, TypeDecl>) -> Type {
    normalize_in(t, types, None)
}

/// The declared types [`normalize_in`] is inside, as they resolve, innermost first.
struct Inside<'a>(&'a Type, Option<&'a Inside<'a>>);

fn normalize_in(t: &Type, types: &HashMap<String, TypeDecl>, inside: Option<&Inside<'_>>) -> Type {
    // An `any P` has one spelling, and a value enters it by its name.
    if crate::any::of(t).is_some() {
        return t.clone();
    }
    let resolved = resolve(t, types);
    let here = Inside(&resolved, inside);
    let named = matches!(t, Type::Named(_) | Type::App(Head::Decl(_), _));
    if named && std::iter::successors(inside, |i| i.1).any(|i| *i.0 == resolved) {
        return t.clone();
    }
    let inside = if named { Some(&here) } else { inside };
    let norm = |x: &Type| normalize_in(x, types, inside);
    match &resolved {
        Type::Fn(ps, r) => Type::Fn(ps.iter().map(norm).collect(), Box::new(norm(r))),
        arr_ty if let Some(i) = arr_ty.array_of() => Type::array(norm(i)),
        map_ty if let Some((k, v)) = map_ty.map_of() => Type::map(norm(k), norm(v)),
        // Every sum, `Option` and `Result` included. Payloads normalize too, or
        // a sum registers under a spelling the dispatcher does not look up.
        Type::Enum(vs) => Type::Enum(
            vs.iter()
                .map(|v| EnumVariant {
                    name: v.name.clone(),
                    payload: v.payload.iter().map(norm).collect(),
                })
                .collect(),
        ),
        Type::Record(fs) => Type::Record(
            fs.iter()
                .map(|f| Field {
                    name: f.name.clone(),
                    ty: norm(&f.ty),
                    placed: f.placed,
                })
                .collect(),
        ),
        t => match t.as_inline() {
            Some((Intrinsic::ArrayN, i, n)) => Type::inline(Intrinsic::ArrayN, norm(i), n),
            _ => t.clone(),
        },
    }
}

/// Whether a `Map` holds each key of type `ty` behind its hash, eight bytes before it: a
/// record or a union that is not its own bytes ([`key_packs`]).
pub fn key_hashed(ty: &Type, types: &dyn Decls) -> bool {
    let t = resolved(ty, types);
    matches!(*t, Type::Record(_) | Type::Enum(_)) && key_packs(&t, types) != Some(true)
}

/// Whether a `Map` key of the resolved type `ty` is its bytes: integers,
/// `Bool`, records of such and fieldless enums, which a map packs and hashes
/// inline. Any other key is hashed and compared through its `Hashable` and
/// `Eq` impls. `None` where it holds a float, which no map keys on.
pub fn key_packs(ty: &Type, types: &dyn Decls) -> Option<bool> {
    match ty {
        t if t.is_integral() || *t == Type::Bool => Some(true),
        Type::Float | Type::Float32 => None,
        Type::Record(fs) => fs.iter().try_fold(true, |packs, f| {
            Some(key_packs(&resolve(&f.ty, types), types)? && packs)
        }),
        Type::Enum(vs) => Some(vs.iter().all(|v| v.payload.is_empty())),
        _ => Some(false),
    }
}

/// Reduces `ty` to its structural form: a named type to its base, an
/// application to its substituted base, a transformer to a `Record`, and
/// `lazy T` to `fn() -> T`. An unknown name is `Unit`.
pub fn resolve(ty: &Type, types: &dyn Decls) -> Type {
    resolved(ty, types).into_owned()
}

/// The type whose values `ty`'s values are in memory: [`resolve`], then an
/// ambient refinement (`String`), which `resolve` keeps by name, to its base.
/// A refinement adds a rule, never a layout, so every walk over storage (free,
/// copy, element access) reads this; what the name means (printing, a key)
/// reads [`resolve`].
pub fn represented<'a>(ty: &'a Type, types: &'a dyn Decls) -> Cow<'a, Type> {
    let r = resolved(ty, types);
    match &*r {
        Type::Named(n) if let Some(d) = crate::prelude::ambient_type(n) => resolved(&d.base, types),
        _ => r,
    }
}

/// [`resolve`], borrowing `ty` or a declaration's base where nothing is built.
pub fn resolved<'a>(ty: &'a Type, types: &'a dyn Decls) -> Cow<'a, Type> {
    resolve_d(ty, types, 0)
}

/// The fields of `ty` if it resolves to a record.
pub fn record_fields<'a>(ty: &'a Type, types: &'a dyn Decls) -> Option<Cow<'a, [Field]>> {
    match resolved(ty, types) {
        Cow::Borrowed(Type::Record(f)) => Some(Cow::Borrowed(f)),
        Cow::Owned(Type::Record(f)) => Some(Cow::Owned(f)),
        _ => None,
    }
}

fn resolve_d<'a>(ty: &'a Type, types: &'a dyn Decls, depth: usize) -> Cow<'a, Type> {
    use Cow::{Borrowed, Owned};
    if depth > MAX_DEPTH {
        return Owned(Type::Unit);
    }
    match ty {
        // `String` resolves to itself, not to its bytes: the passes after the
        // checker lower it as a type of its own. The checker reads its
        // declaration where a value crosses to or from `Array<UInt8>`.
        Type::Named(n) if n == crate::ast::STRING => Borrowed(ty),
        // The builtin opaque `Code` and `Name` resolve to themselves; a user
        // declaration wins.
        Type::Named(n) if crate::ast::is_gen_handle(n) && types.decl(n).is_none() => Borrowed(ty),
        Type::Named(n) => match types.decl(n) {
            Some(d) => match types.joined(d) {
                Some(c) => Borrowed(&c.sum),
                None => resolve_d(&d.base, types, depth + 1),
            },
            None => match crate::prelude::gen_record(n) {
                Some(d) => Borrowed(&d.base),
                None => Owned(Type::Unit),
            },
        },
        Type::Literal(l) => Owned(l.ty()),
        // A union's members share one base.
        Type::Union(_) if let Some(ms) = cases(ty, types) => Owned(sum_of_cases(&ms, types)),
        Type::Union(ms) => match ms.first() {
            Some(m) => resolve_d(m, types, depth + 1),
            None => Owned(Type::Unit),
        },
        Type::App(Head::Decl(name), args) => match types.decl(name) {
            Some(d) if d.type_params.len() == args.len() => {
                let s = solved(d, args);
                // A field of a literal type is stored by no case, and only an
                // argument can make one of a parameter.
                let stored = |a: &Arg| a.ty().is_none_or(|t| !one_value(t, types));
                if let Some(c) = types.joined(d).filter(|_| args.iter().all(stored)) {
                    return Owned(substitute(&c.sum, &s));
                }
                let based = substitute(&d.base, &s);
                Owned(resolve_d(&based, types, depth + 1).into_owned())
            }
            _ => Owned(Type::Unit),
        },
        Type::Omit(base, keys) => Owned(match fields_d(base, types, depth) {
            Some(fs) => Type::Record(fs.into_iter().filter(|f| !keys.contains(&f.name)).collect()),
            None => Type::Unit,
        }),
        Type::Pick(base, keys) => Owned(match fields_d(base, types, depth) {
            Some(fs) => Type::Record(fs.into_iter().filter(|f| keys.contains(&f.name)).collect()),
            None => Type::Unit,
        }),
        Type::Merge(a, b) => Owned(
            match (fields_d(a, types, depth), fields_d(b, types, depth)) {
                (Some(fa), Some(fb)) => Type::Record(merge_fields(fa, fb)),
                _ => Type::Unit,
            },
        ),
        Type::Partial(base) => Owned(match fields_d(base, types, depth) {
            Some(fs) => Type::Record(
                fs.into_iter()
                    .map(|f| Field {
                        name: f.name,
                        ty: Type::option(f.ty),
                        placed: false,
                    })
                    .collect(),
            ),
            None => Type::Unit,
        }),
        // `lazy T` is a stored nullary closure, `fn() -> T` with `T` as
        // written, as `resolve` leaves a `fn` type's parts. A record's fields
        // are not resolved, so `Field.ty` keeps the marker for the read, the
        // codec and reflection, which force it.
        Type::Lazy(inner) => Owned(Type::Fn(Vec::new(), inner.clone())),
        // A vector holds its lanes themselves, so one of `Whole` is one of `Int64`.
        other => match crate::vector::of(other) {
            Some((lane @ Type::Named(_), n)) => {
                let lane = resolve_d(lane, types, depth + 1).into_owned();
                Owned(crate::vector::with(lane, n.clone()))
            }
            _ => Borrowed(other),
        },
    }
}

/// What an `Option<T>` carries ([`crate::sums::option`]).
pub fn option_payload(ty: &Type) -> Option<&Type> {
    let sum = crate::sums::option();
    match ty {
        Type::Enum(vs) if sum.is(vs) => sum.args(vs).next(),
        _ => None,
    }
}

/// What a `Result<T, E>` carries, as `(T, E)` ([`crate::sums::result`]).
pub fn result_payloads(ty: &Type) -> Option<(&Type, &Type)> {
    let sum = crate::sums::result();
    match ty {
        Type::Enum(vs) if sum.is(vs) => {
            let mut args = sum.args(vs);
            Some((args.next()?, args.next()?))
        }
        _ => None,
    }
}

/// Whether a declaration's `base` is an ambient sum, as in
/// `type Maybe = Option<Int64>`.
pub fn is_sum_alias(base: &Type) -> bool {
    matches!(base, Type::Enum(vs) if crate::sums::of_variants(vs).is_some())
}

/// Whether `d` is an alias with no `where`: of a scalar, a function type or a
/// constructor the compiler supplies. A record or a union of its own is none.
pub fn names(d: &TypeDecl) -> bool {
    d.predicate.is_none()
        && match &d.base {
            Type::App(Head::Intrinsic(_), _) | Type::Fn(..) => true,
            Type::Int | Type::IntN { .. } | Type::Float | Type::Float32 | Type::Bool => true,
            b => is_sum_alias(b) || b.is_string(),
        }
}

/// What `ty` names, where its declaration is an alias ([`names`]), applied to
/// the arguments `ty` writes.
pub fn aliased<'a>(ty: &'a Type, types: &'a dyn Decls) -> Option<Cow<'a, Type>> {
    let d = types.decl(decl_name(ty)?).filter(|d| names(d))?;
    Some(match ty {
        Type::App(..) => resolved(ty, types),
        _ => Cow::Borrowed(&d.base),
    })
}

/// What `ty` names at the end of a chain of aliases, where it names one.
pub fn chained(ty: &Type, types: &dyn Decls) -> Option<Type> {
    let mut ty = Cow::Borrowed(ty);
    let mut seen: Vec<String> = Vec::new();
    while let Some(n) = decl_name(&ty).filter(|_| !ty.is_string()) {
        // An alias that names itself ends at nothing.
        if seen.iter().any(|s| s == n) {
            return None;
        }
        seen.push(n.to_string());
        let d = types.decl(n).filter(|d| d.predicate.is_none())?;
        ty = Cow::Owned(based(&ty, types, |_| fits_kinds(d, &ty, types))?);
        if names(d) {
            return Some(ty.into_owned());
        }
    }
    None
}

/// Whether `a` and `b` are one type, an alias being the type it names at any
/// depth.
pub fn same(a: &Type, b: &Type, types: &dyn Decls) -> bool {
    same_in(a, b, types, &mut Vec::new())
}

/// [`same`] where `open` holds the pairs being compared: a recursive type meets
/// its own pair again, and the parts beside it answer.
fn same_in(a: &Type, b: &Type, types: &dyn Decls, open: &mut Vec<(Type, Type)>) -> bool {
    if a == b || open.iter().any(|(x, y)| x == a && y == b) {
        return true;
    }
    open.push((a.clone(), b.clone()));
    let named = |t: &Type| chained(t, types).unwrap_or_else(|| t.clone());
    let (a, b) = (named(a), named(b));
    let shell = |t: &Type| {
        let mut t = t.clone();
        t.children_mut().for_each(|c| *c = Type::Err);
        t
    };
    shell(&a) == shell(&b)
        && (a.children().zip(b.children())).all(|(x, y)| same_in(x, y, types, open))
}

/// Whether each argument `ty` writes has the kind of the parameter of `d` it is
/// for, a constant in the range of its type.
pub fn fits_kinds(d: &TypeDecl, ty: &Type, types: &dyn Decls) -> bool {
    let args: &[Arg] = match ty {
        Type::App(_, args) => args,
        _ => &[],
    };
    let fits = |(tp, a): (&crate::ast::TypeParam, &Arg)| match a {
        Arg::Type(_) => tp.kind == crate::ast::Kind::Type,
        Arg::Const(n) => tp.kind.int_type().is_some() && const_fault(n, tp, types).is_none(),
        _ => false,
    };
    d.type_params.len() == args.len() && d.type_params.iter().zip(args).all(fits)
}

/// What a `lazy T` field defers, or `None` for a field not forced on read.
pub fn deferred(ty: &Type) -> Option<&Type> {
    match ty {
        Type::Lazy(inner) => Some(inner),
        _ => None,
    }
}

/// A field's type as a read sees it: `lazy T` becomes `T`.
pub fn forced(ty: &Type) -> Type {
    deferred(ty).cloned().unwrap_or_else(|| ty.clone())
}

fn fields_d(ty: &Type, types: &dyn Decls, depth: usize) -> Option<Vec<Field>> {
    match resolve_d(ty, types, depth + 1).into_owned() {
        Type::Record(f) => Some(f),
        _ => None,
    }
}

/// `fa`'s fields in order, `fb` winning on a name clash, then `fb`'s new ones.
fn merge_fields(fa: Vec<Field>, fb: Vec<Field>) -> Vec<Field> {
    let mut out: Vec<Field> = Vec::new();
    for f in fa {
        match fb.iter().find(|x| x.name == f.name) {
            Some(bf) => out.push(bf.clone()),
            None => out.push(f),
        }
    }
    for f in fb {
        if !out.iter().any(|x| x.name == f.name) {
            out.push(f);
        }
    }
    out
}

/// What a `where` predicate has in scope: every field of a record base by name
/// (`Some(i)` is its index), or the whole value as `value`, then each value
/// parameter. The trapping check and the decoder's `validate` both bind
/// exactly this list; neither meets a value parameter, which
/// `ctor::erase_values` erases before the check.
pub fn predicate_binds(decl: &TypeDecl) -> Vec<(String, Type, Option<usize>)> {
    let mut binds: Vec<_> = match &decl.base {
        Type::Record(fs) => fs
            .iter()
            .enumerate()
            .map(|(i, f)| (f.name.clone(), f.ty.clone(), Some(i)))
            .collect(),
        base => vec![("value".to_string(), base.clone(), None)],
    };
    for tp in &decl.type_params {
        if let crate::ast::Kind::Value(ty) = &tp.kind {
            binds.push((tp.name.clone(), ty.clone(), None));
        }
    }
    binds
}

#[cfg(test)]
mod struct_key_tests {
    use super::*;

    /// [`struct_key`] of a fixed set of types, written down so a build that
    /// renders `Type` differently fails naming the type. If it fails, update
    /// the row only while no artifact outside an emitted module carries a key.
    const PINNED: &[(&str, &str)] = &[
        ("Int64", "0b5f608070c6ce3b"),
        ("Int8", "2682e2651c00bb25"),
        ("UInt8", "6b60ff17449c2bfe"),
        ("String", "1b359776dc2c060e"),
        ("Bool", "49f411f0a1a7f719"),
        ("R", "6dc9d47663615470"),
        ("Option<Int64>", "6f617664e3df370a"),
        ("Array<Int64>", "74306b48682b96d5"),
        ("Array<Int64, 4>", "875dace550d855df"),
        ("{ a: Int64 }", "9410e46ed45e2516"),
        ("{ b: Int64 }", "b1e8f1e6073bf44e"),
        ("{ a: String }", "96cd800d0859d869"),
        ("enum { A }", "4312633fc2f748cb"),
        ("Result<Int64, String>", "343b86d743951c03"),
        ("Map<String, Int64>", "8ebd75a2b4694df4"),
        ("Box<Int64>", "9d9e621b715fb71e"),
    ];

    fn pinned_types() -> Vec<(&'static str, Type)> {
        vec![
            ("Int64", Type::Int),
            (
                "Int8",
                Type::IntN {
                    bits: 8,
                    signed: true,
                },
            ),
            (
                "UInt8",
                Type::IntN {
                    bits: 8,
                    signed: false,
                },
            ),
            ("String", Type::string()),
            ("Bool", Type::Bool),
            ("R", Type::Named("R".into())),
            ("Option<Int64>", Type::option(Type::Int)),
            ("Array<Int64>", Type::array(Type::Int)),
            (
                "Array<Int64, 4>",
                Type::inline(Intrinsic::ArrayN, Type::Int, 4),
            ),
            (
                "{ a: Int64 }",
                Type::Record(vec![Field {
                    name: "a".into(),
                    ty: Type::Int,
                    placed: false,
                }]),
            ),
            (
                "{ b: Int64 }",
                Type::Record(vec![Field {
                    name: "b".into(),
                    ty: Type::Int,
                    placed: false,
                }]),
            ),
            (
                "{ a: String }",
                Type::Record(vec![Field {
                    name: "a".into(),
                    ty: Type::string(),
                    placed: false,
                }]),
            ),
            (
                "enum { A }",
                Type::Enum(vec![EnumVariant {
                    name: "A".into(),
                    payload: vec![Type::Int],
                }]),
            ),
            (
                "Result<Int64, String>",
                Type::result(Type::Int, Type::string()),
            ),
            ("Map<String, Int64>", Type::map(Type::string(), Type::Int)),
            ("Box<Int64>", Type::app("Box", [Type::Int])),
        ]
    }

    #[test]
    fn struct_key_is_pinned() {
        let rows = pinned_types();
        assert_eq!(rows.len(), PINNED.len(), "a pinned row lost its type");
        for ((label, ty), (plabel, want)) in rows.iter().zip(PINNED) {
            assert_eq!(label, plabel, "the two lists drifted apart");
            assert_eq!(
                &struct_key(ty),
                want,
                "the structural identity of `{label}` moved: `Debug` for Type \
                 renders differently than it did when this row was written, so \
                 every synthesized symbol keyed on a type has been renamed"
            );
        }
    }

    #[test]
    fn struct_key_is_injective_over_generated_types() {
        let f = |n: &str, t: Type| Field {
            name: n.to_string(),
            ty: t,
            placed: false,
        };
        let mut seeds = vec![
            Type::Int,
            Type::IntN {
                bits: 8,
                signed: true,
            },
            Type::IntN {
                bits: 8,
                signed: false,
            },
            Type::IntN {
                bits: 64,
                signed: true,
            },
            Type::Float,
            Type::Float32,
            Type::Bool,
            Type::string(),
            Type::Unit,
            // Names the readable mangle collapses with structural types.
            Type::Named("OptInt64".into()),
            Type::Named("Rec".into()),
            Type::Named("Xf".into()),
            Type::Named("R".into()),
            Type::Param("R".into()),
            Type::Record(vec![]),
            Type::Record(vec![f("a", Type::Int)]),
            Type::Record(vec![f("b", Type::Int)]),
            Type::Record(vec![f("a", Type::string())]),
            Type::Record(vec![f("a", Type::Int), f("b", Type::Int)]),
            Type::Enum(vec![]),
            Type::Enum(vec![EnumVariant {
                name: "A".into(),
                payload: vec![],
            }]),
            Type::Enum(vec![EnumVariant {
                name: "A".into(),
                payload: vec![Type::Int],
            }]),
            Type::Omit(Box::new(Type::Named("R".into())), vec!["a".into()]),
            Type::Omit(Box::new(Type::Named("R".into())), vec!["b".into()]),
            Type::Pick(Box::new(Type::Named("R".into())), vec!["a".into()]),
            Type::Partial(Box::new(Type::Named("R".into()))),
            Type::Never,
            Type::Err,
        ];
        assert_eq!(Type::option(Type::Int).to_string(), "Option<Int64>");

        for round in 0..2 {
            let base: Vec<Type> = if round == 0 {
                seeds.clone()
            } else {
                seeds[..320].to_vec()
            };
            let pairs: Vec<Type> = base[..8.min(base.len())].to_vec();
            for t in &base {
                let b = || Box::new(t.clone());
                seeds.extend([
                    Type::option(t.clone()),
                    Type::array(t.clone()),
                    Type::inline(Intrinsic::ArrayN, t.clone(), 4),
                    Type::inline(Intrinsic::ArrayN, t.clone(), 8),
                    Type::inline(Intrinsic::BoundedArray, t.clone(), 4),
                    Type::stream(t.clone()),
                    Type::Lazy(b()),
                    Type::app("P", [t.clone()]),
                    Type::app("Q", [t.clone()]),
                    Type::Fn(vec![], b()),
                    Type::Fn(vec![t.clone()], Box::new(Type::Unit)),
                    Type::Record(vec![f("a", t.clone())]),
                    Type::Enum(vec![EnumVariant {
                        name: "V".into(),
                        payload: vec![t.clone()],
                    }]),
                ]);
            }
            for a in &pairs {
                for c in &pairs {
                    seeds.extend([
                        Type::result(a.clone(), c.clone()),
                        Type::map(a.clone(), c.clone()),
                        Type::app("P", [a.clone(), c.clone()]),
                        Type::Fn(vec![a.clone(), c.clone()], Box::new(Type::Unit)),
                    ]);
                }
            }
        }

        let mut seen: HashMap<String, Type> = HashMap::new();
        for ty in &seeds {
            let k = struct_key(ty);
            if let Some(prev) = seen.insert(k.clone(), ty.clone()) {
                assert_eq!(
                    &prev, ty,
                    "two distinct types share the identity `{k}`: every symbol \
                     keyed on it emits one body and routes both types through it"
                );
            }
        }
        assert!(
            seeds.len() > 5_000,
            "only {} types generated; the coverage shrank",
            seeds.len()
        );
    }

    #[test]
    fn the_json_codec_names_are_the_shared_identity() {
        let ty = Type::Record(vec![Field {
            name: "a".into(),
            ty: Type::Int,
            placed: false,
        }]);
        let k = struct_key(&ty);
        let enc = crate::gen::derived_name(crate::loader::JSON_ENCODERS, &ty);
        let dec = crate::gen::derived_name(crate::loader::JSON_DECODERS, &ty);
        assert!(enc.ends_with(&k));
        assert!(dec.ends_with(&k));
        assert_ne!(enc, dec);
    }
}

#[cfg(test)]
mod json_schema_tests {
    use super::*;

    fn schema_of(src: &str, name: &str) -> String {
        let toks = crate::lexer::lex(src).expect("lex");
        let prog = crate::parser::parse(toks).expect("parse");
        let types: HashMap<String, TypeDecl> = prog
            .type_decls
            .iter()
            .map(|t| (t.name.clone(), t.clone()))
            .collect();
        json_schema_string(&types[name], &types)
    }

    #[test]
    fn exclusive_bounds_and_multiple_of() {
        assert_eq!(
            schema_of("type Even = Int64 where value % 2 == 0", "Even"),
            "{\"$schema\":\"https://json-schema.org/draft/2020-12/schema\",\"type\":\"integer\",\"multipleOf\":2}"
        );
        assert_eq!(
            schema_of("type Big = Int64 where value > 100", "Big"),
            "{\"$schema\":\"https://json-schema.org/draft/2020-12/schema\",\"type\":\"integer\",\"exclusiveMinimum\":100}"
        );
    }

    #[test]
    fn negative_bound_is_captured() {
        assert_eq!(
            schema_of("type Temp = Float64 where value >= -273.15", "Temp"),
            "{\"$schema\":\"https://json-schema.org/draft/2020-12/schema\",\"type\":\"number\",\"minimum\":-273.15}"
        );
    }

    #[test]
    fn negative_integer_bound_is_captured() {
        assert_eq!(
            schema_of("type Debt = Int64 where value >= -5 && value <= 5", "Debt"),
            "{\"$schema\":\"https://json-schema.org/draft/2020-12/schema\",\"type\":\"integer\",\"minimum\":-5,\"maximum\":5}"
        );
    }

    #[test]
    fn array_field_uses_items() {
        assert_eq!(
            schema_of("type Bag = { tags: Array<String> }", "Bag"),
            "{\"$schema\":\"https://json-schema.org/draft/2020-12/schema\",\"type\":\"object\",\
             \"properties\":{\"tags\":{\"type\":\"array\",\"items\":{\"type\":\"string\"}}},\"required\":[\"tags\"]}"
        );
    }

    #[test]
    fn string_exclusive_length_floors_to_inclusive() {
        assert_eq!(
            schema_of("type S = String where value.byteLength > 2", "S"),
            "{\"$schema\":\"https://json-schema.org/draft/2020-12/schema\",\"type\":\"string\",\"minLength\":3}"
        );
    }

    #[test]
    fn exclusive_length_bound_at_the_i64_edge_saturates() {
        assert_eq!(
            schema_of(
                "type Edge = String where value.byteLength > 9223372036854775807",
                "Edge"
            ),
            "{\"$schema\":\"https://json-schema.org/draft/2020-12/schema\",\"type\":\"string\",\"minLength\":9223372036854775807}"
        );
    }

    #[test]
    fn not_equal_maps_to_not_const() {
        assert_eq!(
            schema_of(
                "type Score = Int64 where value > 0 && value % 2 == 0 && value != 100",
                "Score"
            ),
            "{\"$schema\":\"https://json-schema.org/draft/2020-12/schema\",\"type\":\"integer\",\
             \"exclusiveMinimum\":0,\"multipleOf\":2,\"not\":{\"const\":100}}"
        );
    }

    #[test]
    fn disjunction_is_documented_not_dropped() {
        assert_eq!(
            schema_of(
                "type Small = Int64 where value < 10 || value > 1000",
                "Small"
            ),
            "{\"$schema\":\"https://json-schema.org/draft/2020-12/schema\",\"type\":\"integer\",\
             \"$comment\":\"constrained by: value < 10 || value > 1000\"}"
        );
    }

    #[test]
    fn partial_capture_keeps_mapped_parts_and_comments() {
        // The disjunction makes the capture partial: the bound stays and the
        // whole predicate is documented.
        let s = schema_of(
            "type T = Int64 where value >= 0 && (value < 3 || value > 5)",
            "T",
        );
        assert!(s.contains("\"minimum\":0"), "keeps mapped bound: {s}");
        assert!(
            s.contains("\"$comment\":\"constrained by:"),
            "documents remainder: {s}"
        );
    }

    /// The strict reader must read back everything `jsonSchema` emits,
    /// control bytes in a pattern included.
    #[test]
    fn a_hostile_pattern_round_trips_through_the_strict_reader() {
        for (src, name) in [
            ("type T = String where value =~ \"a\\rb\"", "T"),
            ("type T = String where value =~ \"a\\tb\\nc\"", "T"),
            // Through the `$comment` path.
            (
                "type T = String where value =~ \"a\\rb\" || value.byteLength > 2",
                "T",
            ),
        ] {
            let s = schema_of(src, name);
            assert!(
                !s.bytes().any(|b| b < 0x20),
                "raw control byte in a JSON string ({src}): {s:?}"
            );
            crate::schema::parse_json(&s).unwrap_or_else(|e| {
                panic!("strict reader refused its own output ({src}): {e:?}\n{s}")
            });
        }
    }

    /// Every doc of a declaration and of its members is a description, and an
    /// import of the document gives each back.
    #[test]
    fn docs_are_descriptions_and_survive_an_import() {
        let src =
            "/// A \"job\".\ntype Job = {\n/// How many\n/// times.\nn: Int64 where value > 3,\n\
                   tone: Tone,\n/// Its state.\nstate: State }\n\
                   /// Loud.\ntype High = {}\ntype Low = {}\ntype Tone = High | Low\n\
                   type Failed = {\n/// With a reason.\nwhy: String }\n\
                   type Done = {}\ntype State = Failed | Done";
        let s = schema_of(src, "Job");
        for part in [
            "\"description\":\"A \\\"job\\\".\",\"type\":\"object\"",
            "\"n\":{\"description\":\"How many\\ntimes.\",\"type\":\"integer\"",
            "\"state\":{\"description\":\"Its state.\",\"$ref\":",
            "{\"oneOf\":[{\"description\":\"Loud.\",\"const\":\"High\"},{\"const\":\"Low\"}]}",
            "\"why\":{\"description\":\"With a reason.\",\"type\":\"string\"}",
        ] {
            assert!(s.contains(part), "no `{part}` in {s}");
        }
        let titled = s.replacen('{', "{\"title\":\"Job\",", 1);
        let read =
            crate::schema::synthesize(&titled, None, "job.json").expect("reads its own output");
        let of = |n: &str| read.iter().find(|d| d.name == n).expect("declared");
        assert_eq!(of("Job").doc.as_deref(), Some("A \"job\"."));
        assert_eq!(of("Job").member_doc("n"), Some("How many\ntimes."));
        assert_eq!(of("Job").member_doc("tone"), None);
        assert_eq!(of("High").doc.as_deref(), Some("Loud."));
        assert_eq!(of("Failed").member_doc("why"), Some("With a reason."));
    }

    #[test]
    fn recursive_record_terminates_with_root_ref() {
        let s = schema_of("type Node = { name: String, next: Option<Node> }", "Node");
        assert!(s.contains("\"next\":{\"$ref\":\"#\"}"), "{s}");
        assert!(s.contains("\"name\":{\"type\":\"string\"}"), "{s}");
    }

    #[test]
    fn mutually_recursive_records_terminate() {
        let s = schema_of(
            "type A = { b: Option<B> } \
             type B = { a: Option<A> }",
            "A",
        );
        assert!(s.contains("\"b\":{\"$ref\":\"#/$defs/B\"}"), "{s}");
        assert!(
            s.contains(
                "\"$defs\":{\"B\":{\"type\":\"object\",\"properties\":{\"a\":{\"$ref\":\"#\"}}}}"
            ),
            "{s}"
        );
    }

    #[test]
    fn repeated_reference_shares_one_def() {
        let s = schema_of(
            "type Age = Int64 where value >= 18 \
             type Pair = { x: Age, y: Age }",
            "Pair",
        );
        assert_eq!(s.matches("{\"$ref\":\"#/$defs/Age\"}").count(), 2, "{s}");
        assert_eq!(s.matches("\"minimum\":18").count(), 1, "{s}");
    }

    #[test]
    fn sized_ints_emit_width_bounds() {
        assert_eq!(
            schema_of("type Byte = UInt8", "Byte"),
            "{\"$schema\":\"https://json-schema.org/draft/2020-12/schema\",\
             \"type\":\"integer\",\"minimum\":0,\"maximum\":255}"
        );
        assert_eq!(
            schema_of("type Small = Int16", "Small"),
            "{\"$schema\":\"https://json-schema.org/draft/2020-12/schema\",\
             \"type\":\"integer\",\"minimum\":-32768,\"maximum\":32767}"
        );
        assert_eq!(
            schema_of("type Big = UInt64", "Big"),
            "{\"$schema\":\"https://json-schema.org/draft/2020-12/schema\",\
             \"type\":\"integer\",\"minimum\":0}"
        );
    }

    #[test]
    fn refined_sized_int_merges_bounds_canonically() {
        assert_eq!(
            schema_of("type Small = UInt8 where value >= 3", "Small"),
            "{\"$schema\":\"https://json-schema.org/draft/2020-12/schema\",\
             \"type\":\"integer\",\"minimum\":3,\"maximum\":255}"
        );
    }

    #[test]
    fn a_union_of_empty_records_emits_enum_schema() {
        assert_eq!(
            schema_of(
                "type Red = {} type Green = {} type Blue = {} type Color = Red | Green | Blue",
                "Color"
            ),
            "{\"$schema\":\"https://json-schema.org/draft/2020-12/schema\",\
             \"enum\":[\"Red\",\"Green\",\"Blue\"]}"
        );
    }

    #[test]
    fn a_union_of_records_emits_oneof() {
        let s = schema_of(
            "type Circle = { value: Int64 } type Rect = { first: Int64, second: Int64 } type Dot = {} type Shape = Circle | Rect | Dot",
            "Shape",
        );
        assert_eq!(
            s,
            "{\"$schema\":\"https://json-schema.org/draft/2020-12/schema\",\
             \"oneOf\":[\
             {\"type\":\"object\",\"properties\":{\"Circle\":{\"$ref\":\"#/$defs/Circle\"}},\"required\":[\"Circle\"]},\
             {\"type\":\"object\",\"properties\":{\"Rect\":{\"$ref\":\"#/$defs/Rect\"}},\"required\":[\"Rect\"]},\
             {\"const\":\"Dot\"}],\
             \"$defs\":{\"Circle\":{\"type\":\"object\",\"properties\":{\"value\":{\"type\":\"integer\"}},\"required\":[\"value\"]},\
             \"Rect\":{\"type\":\"object\",\"properties\":{\"first\":{\"type\":\"integer\"},\"second\":{\"type\":\"integer\"}},\"required\":[\"first\",\"second\"]}}}"
        );
    }

    #[test]
    fn result_emits_ok_err_oneof() {
        let s = schema_of("type R = { r: Result<Int64, String> }", "R");
        assert!(
            s.contains(
                "\"oneOf\":[\
                 {\"type\":\"object\",\"properties\":{\"Ok\":{\"type\":\"integer\"}},\"required\":[\"Ok\"]},\
                 {\"type\":\"object\",\"properties\":{\"Err\":{\"type\":\"string\"}},\"required\":[\"Err\"]}]"
            ),
            "{s}"
        );
    }
}

/// The argument type `aty` as the parameter type `pty` reads it: a type over a
/// container or a union counts as that one where `pty` spells one, so
/// [`solve_param`] binds from it.
pub fn taken_as<'t>(pty: &Type, aty: &'t Type, decls: &'t dyn Decls) -> Cow<'t, Type> {
    match (pty, aty) {
        (Type::App(..) | Type::Enum(_), Type::Named(_)) => resolved(aty, decls),
        _ => Cow::Borrowed(aty),
    }
}

/// Binds type parameters by matching a parameter type against a concrete
/// argument type, as the checker's `unify` does without its errors: the same
/// constructor recurses, a different one binds nothing. The outer match has no
/// `_` arm, so a new [`Type`] variant must answer.
pub fn solve_param(pty: &Type, aty: &Type, subst: &mut HashMap<String, Bound>) {
    match pty {
        Type::Param(t) => {
            subst
                .entry(t.to_string())
                .or_insert_with(|| Bound::Type(aty.clone()));
        }
        // An array literal is a fixed `[N x T]` until `coerce` reshapes it,
        // after this solve, so a growable or small parameter binds its
        // element from one, and its length only from its own head.
        // An `Array<T>` parameter also binds `T` from an `Array<T, N>`.
        ref arr_ty if let Some(p) = arr_ty.array_of() => {
            if let Some(a) = aty.array_of().or(aty
                .as_intrinsic()
                .and_then(|(k, a, _)| (k == Intrinsic::ArrayN).then_some(a)))
            {
                solve_param(p, a, subst);
            }
        }
        _ if let Some(signed) = pty.open_int() => {
            let (Some((_, p)), Some((s, a))) = (pty.int_size(), aty.int_size()) else {
                return;
            };
            if let Some(p) = p.as_param().filter(|_| s == signed) {
                (subst.entry(p.clone())).or_insert(Bound::Const(a));
            }
        }
        Type::App(pn, pa) => {
            if let Type::App(an, aa) = aty {
                let small = *pn == Head::Intrinsic(Intrinsic::BoundedArray)
                    && *an == Head::Intrinsic(Intrinsic::ArrayN);
                if (pn == an || small) && pa.len() == aa.len() {
                    for (p, a) in pa.iter().zip(aa) {
                        match (p, a) {
                            (Arg::Type(p), Arg::Type(a)) => solve_param(p, a, subst),
                            (Arg::Const(p), a) if pn == an && a.ty().is_none() => {
                                let Some(p) = p.as_param() else { continue };
                                subst.entry(p.clone()).or_insert_with(|| a.clone().into());
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        Type::Fn(pp, pr) => {
            if let Type::Fn(ap, ar) = aty {
                if pp.len() == ap.len() {
                    for (p, a) in pp.iter().zip(ap) {
                        solve_param(p, a, subst);
                    }
                    solve_param(pr, ar, subst);
                }
            }
        }
        // By field name: width subtyping allows extra fields in any order.
        Type::Record(pf) => {
            if let Type::Record(af) = aty {
                for p in pf {
                    if let Some(a) = af.iter().find(|a| a.name == p.name) {
                        solve_param(&p.ty, &a.ty, subst);
                    }
                }
            }
        }
        Type::Enum(pv) => {
            if let Type::Enum(av) = aty {
                for p in pv {
                    if let Some(a) = av.iter().find(|a| a.name == p.name) {
                        for (pp, ap) in p.payload.iter().zip(&a.payload) {
                            solve_param(pp, ap, subst);
                        }
                    }
                }
            }
        }
        // The argument may arrive resolved, as `fn() -> T`.
        Type::Lazy(p) => match aty {
            Type::Lazy(a) => solve_param(p, a, subst),
            Type::Fn(ap, ar) if ap.is_empty() => solve_param(p, ar, subst),
            _ => {}
        },
        // The checker expands transformers first, so these arms are not taken.
        Type::Partial(p) => {
            if let Type::Partial(a) = aty {
                solve_param(p, a, subst);
            }
        }
        Type::Omit(p, pk) => {
            if let Type::Omit(a, ak) = aty {
                if pk == ak {
                    solve_param(p, a, subst);
                }
            }
        }
        Type::Pick(p, pk) => {
            if let Type::Pick(a, ak) = aty {
                if pk == ak {
                    solve_param(p, a, subst);
                }
            }
        }
        Type::Merge(p1, p2) => {
            if let Type::Merge(a1, a2) = aty {
                solve_param(p1, a1, subst);
                solve_param(p2, a2, subst);
            }
        }
        Type::Int
        | Type::IntN { .. }
        | Type::Float
        | Type::Float32
        | Type::Bool
        | Type::Unit
        | Type::Named(_)
        | Type::Literal(_)
        | Type::Union(_)
        | Type::Never
        | Type::Order(_)
        | Type::Err => {}
        // `Elem<O>` binds nothing: a call writes its order.
        Type::Elem(_) => {}
    }
}

#[cfg(test)]
mod sum_alias_tests {
    use super::*;

    fn decl_of(src: &str, name: &str) -> TypeDecl {
        let toks = crate::lexer::lex(src).expect("lex");
        let prog = crate::parser::parse(toks).expect("parse");
        prog.type_decls
            .into_iter()
            .find(|t| t.name == name)
            .expect("declaration")
    }

    #[test]
    fn a_result_alias_is_a_sum_alias() {
        for src in [
            "export type DeleteResult = Result<Bool, String>",
            "type DeleteResult = Result<Int64, String>",
        ] {
            let d = decl_of(src, "DeleteResult");
            assert!(is_sum_alias(&d.base), "{src}");
        }
    }

    #[test]
    fn a_sum_spelled_as_its_variant_list_is_a_sum() {
        let types = HashMap::new();
        for ty in [
            Type::option(Type::Int),
            Type::result(Type::Bool, Type::string()),
        ] {
            let base = resolve(&ty, &types);
            assert!(matches!(base, Type::Enum(_)), "{ty} resolves to an enum");
            assert!(is_sum_alias(&base), "{ty}");
        }
    }
}
