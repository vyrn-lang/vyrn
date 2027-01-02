//! The run-time layout of a type, for every reader: the checker, the core
//! builder and an emitter. [`shape_of`] maps a type to its machine [`Shape`],
//! [`Shape::layout`] measures it, [`header_part`] reads a built-in header's
//! field off [`crate::prelude::layouts`], and [`coerce_plan`] picks the rung a
//! value takes across a boundary.
//!
//! An address is as wide as `std/runtime/memory` declares it ([`Width::of`]), and an `i64`
//! is 8-aligned, so with 32-bit addresses `{ ptr, i64, i64 }` is 24 bytes with a
//! hole, not 20. A struct places each member at the next multiple of its alignment and
//! pads its size to its widest member's alignment, as clang does. Every size
//! is a checked `u32`: a wrapped size would pass every later bound, so [`fits`]
//! refuses it.

use crate::hash::QuickMap;
use std::sync::OnceLock;

use crate::ast::{EnumVariant, Field, Head, Intrinsic, Type, TypeDecl};
use crate::prelude::{layouts, LayoutPart};
use crate::types::{record_fields, resolved, Decls};
use crate::validate::required as validation_required;

/// How wide an address of the program is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Width {
    #[default]
    W32,
    W64,
}

impl Width {
    /// The width of the integer that `std/runtime/address` declares its `Addr` as. A table
    /// without it belongs to no program that has an address.
    pub fn of(types: &dyn Decls) -> Width {
        match types.decl(ADDR).map(|d| &d.base) {
            Some(Type::Int | Type::IntN { bits: 64, .. }) => Width::W64,
            _ => Width::W32,
        }
    }

    /// The bytes of an address.
    pub const fn bytes(self) -> u32 {
        match self {
            Width::W32 => 4,
            Width::W64 => 8,
        }
    }

    /// The integer an address is.
    pub fn integer(self) -> Type {
        match self {
            Width::W32 => Type::IntN {
                bits: 32,
                signed: true,
            },
            Width::W64 => Type::Int,
        }
    }
}

/// `std/runtime/address`'s `Addr` as a linked program names it: `loader::ADDRESS_PREFIX` is
/// reserved, so no other declaration has the name.
const ADDR: &str = "address$Addr";

/// One machine scalar: what a load, a store or a call boundary moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Leaf {
    /// A `Bool`: one byte in memory, holding 0 or 1.
    I1,
    I8,
    I16,
    I32,
    I64,
    /// An address.
    Ptr(Width),
    F32,
    F64,
    /// Every SIMD type. The instruction decides the lane interpretation, and a
    /// mask is all-ones or all-zeros lanes.
    V128,
}

impl Leaf {
    /// Bytes in memory.
    pub fn size(self) -> u32 {
        match self {
            Leaf::I1 | Leaf::I8 => 1,
            Leaf::I16 => 2,
            Leaf::I32 | Leaf::F32 => 4,
            Leaf::Ptr(w) => w.bytes(),
            Leaf::I64 | Leaf::F64 => 8,
            Leaf::V128 => 16,
        }
    }

    /// Every leaf is aligned to its size, as clang lays it out on wasm32.
    pub fn align(self) -> u32 {
        self.size()
    }
}

/// The machine shape of a type: what its bytes are, before any offset is
/// computed. Two types with equal shapes have one representation.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Shape {
    /// No bytes: `Unit`, `Never`, and a type that does not resolve.
    Void,
    Leaf(Leaf),
    /// Members in order, each at the next multiple of its alignment.
    Struct(Vec<Shape>),
    /// `n` elements inline, with no header.
    Array(usize, Box<Shape>),
}

/// Where one shape's bytes are: its size, its alignment, and the offset of each
/// field (empty for scalars; for `[N x T]` the stride is `size / N`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub size: u32,
    pub align: u32,
    pub fields: Vec<u32>,
}

impl Shape {
    /// The alignment of this shape: a struct's is its widest member's.
    pub fn align(&self) -> u32 {
        match self {
            Shape::Void => 1,
            Shape::Leaf(l) => l.align(),
            Shape::Struct(members) => members.iter().map(Shape::align).max().unwrap_or(1),
            Shape::Array(_, elem) => elem.align(),
        }
    }

    /// Returns the layout of this shape, or the refusal of one past 4 GB.
    pub fn layout(&self) -> Result<Layout, String> {
        let scalar = |size, align| Layout {
            size,
            align,
            fields: Vec::new(),
        };
        Ok(match self {
            // No bytes, so no padding either.
            Shape::Void => scalar(0, 1),
            Shape::Leaf(l) => scalar(l.size(), l.align()),
            Shape::Struct(members) => {
                // In 64 bits: a total past 4 GB must be refused, and a wrapped
                // `u32` total would be accepted.
                let (mut size, mut fields) = (0u64, Vec::new());
                for m in members {
                    let f = m.layout()?;
                    size = size.next_multiple_of(u64::from(f.align));
                    fields.push(size);
                    size += u64::from(f.size);
                }
                let align = self.align();
                // Tail padding, so `[N x S]` keeps every element aligned.
                let size = fits(size.next_multiple_of(u64::from(align)).into(), "a record")?;
                Layout {
                    size,
                    align,
                    // Every offset is below the size that just fit, so none can
                    // overflow.
                    fields: fields.iter().map(|f| *f as u32).collect(),
                }
            }
            // Every size is already rounded to its alignment, so it is the
            // stride.
            Shape::Array(n, elem) => {
                let e = elem.layout()?;
                scalar(fits(*n as u128 * e.size as u128, "a fixed array")?, e.align)
            }
        })
    }
}

/// Returns `bytes` as a `u32` size, or the refusal.
///
/// A wasm32 memory is `u32`-wide. A wrapped size would pass every later bound
/// (the frame limit, `malloc`, `memory.copy`), so the check sits where the size
/// is measured.
fn fits(bytes: u128, what: &str) -> Result<u32, String> {
    u32::try_from(bytes).map_err(|_| {
        format!(
            "{what} needs {bytes} bytes, past the {} one shape may occupy; \
             a fixed array this big belongs on the heap as `Array<T>`",
            u32::MAX
        )
    })
}

/// The bytes a value of `ty` takes in memory, or `None` past what one shape may occupy
/// and for a type that holds itself.
pub fn bytes_of(ty: &Type, types: &dyn Decls) -> Option<u32> {
    // A number holds no other type, so nothing needs to be kept.
    if ty.is_numeric() {
        return Some(shape_of(ty, types).layout().ok()?.size);
    }
    Some(measured(ty, types, &mut QuickMap::default(), 0)?.size)
}

/// The size and alignment of `ty`, each type inside it measured once: `known` is what
/// the walk has met, `None` where it is still inside that type.
fn measured(
    ty: &Type,
    types: &dyn Decls,
    known: &mut QuickMap<Type, Option<Layout>>,
    depth: u32,
) -> Option<Layout> {
    if let Some(l) = known.get(ty) {
        return l.clone();
    }
    // A type that holds itself at another argument never repeats.
    if depth > 64 {
        return None;
    }
    known.insert(ty.clone(), None);
    let mut whole = true;
    let shape = shape_with(ty, types, &mut |t| {
        let l = measured(t, types, known, depth + 1);
        whole &= l.is_some();
        l.map_or(Shape::Void, |l| stand_in(&l))
    });
    let l = shape.layout().ok().filter(|_| whole);
    known.insert(ty.clone(), l.clone());
    l
}

/// A shape of the size and alignment of `l`.
fn stand_in(l: &Layout) -> Shape {
    let leaf = [Leaf::I8, Leaf::I16, Leaf::I32, Leaf::I64, Leaf::V128]
        .into_iter()
        .find(|f| f.align() == l.align)
        .expect("an alignment is a leaf's");
    Shape::Array((l.size / l.align) as usize, Box::new(Shape::Leaf(leaf)))
}

/// The shape of a Vyrn type: the one match from a type to a memory layout.
/// `ty` is resolved here but not substituted; a caller inside a monomorphized
/// body substitutes first.
pub fn shape_of(ty: &Type, types: &dyn Decls) -> Shape {
    shape_with(ty, types, &mut |t| shape_of(t, types))
}

/// [`shape_of`], with `inner` giving the shape of each type `ty` holds in place.
fn shape_with(ty: &Type, types: &dyn Decls, inner: &mut dyn FnMut(&Type) -> Shape) -> Shape {
    let leaf = Shape::Leaf;
    let words = |n: usize| vec![leaf(Leaf::I64); n];
    let ptr = || Shape::Leaf(Leaf::Ptr(Width::of(types)));
    let st = Shape::Struct;
    match &*crate::types::represented(ty, types) {
        Type::Int => leaf(Leaf::I64),
        Type::IntN { bits, .. } => leaf(match *bits {
            8 => Leaf::I8,
            16 => Leaf::I16,
            32 => Leaf::I32,
            64 => Leaf::I64,
            _ => unreachable!("the frontend builds `IntN` at 8, 16, 32 and 64 bits only"),
        }),
        Type::Float => leaf(Leaf::F64),
        Type::Float32 => leaf(Leaf::F32),
        ref v if let Some((n, lane)) = v.lanes() => {
            match crate::vector::parts(&lane, u32::from(n)) {
                1 => leaf(Leaf::V128),
                parts => st(vec![leaf(Leaf::V128); parts as usize]),
            }
        }
        Type::Bool => leaf(Leaf::I1),
        // A task handle is a pointer to its block.
        Type::App(Head::Intrinsic(Intrinsic::Task), _) => ptr(),
        // `Never` carries no value, so it lowers like `Unit`.
        Type::Unit | Type::Never => Shape::Void,
        // The address of its heap block ([`array_block`]); 0 is the empty array.
        ref arr_ty if let Some(_) = arr_ty.array_of() => ptr(),
        // `{ ptr data, i64 len, i64 tag, i64 pay, i64 cur, i64 gen }`. A
        // negative `tag` is a buffer: `data`/`len` are the array and `cur` the
        // read position. Otherwise it is a step: `tag`/`pay` are a `fn` value,
        // `cur`/`gen` the `Ref<Int64>` cursor it is called with, `len` is 1 once
        // the step answers `None`, and `data` is null. The pairs sit 8-aligned so
        // `&s + 16` and `&s + 32` are those values. Nothing reads a field whose
        // variant it has not tested.
        Type::App(Head::Intrinsic(Intrinsic::Stream), _) => st([vec![ptr()], words(5)].concat()),
        Type::App(Head::Intrinsic(Intrinsic::Map), _) => {
            header(layouts::map::PARTS, Shape::Void, Width::of(types))
        }
        t @ Type::App(Head::Intrinsic(_), _) => match t.as_inline() {
            Some((Intrinsic::ArrayN, elem, n)) => Shape::Array(n, Box::new(inner(elem))),
            Some((Intrinsic::BoundedArray, elem, n)) => header(
                layouts::bounded_array::PARTS,
                Shape::Array(n, Box::new(inner(elem))),
                Width::of(types),
            ),
            _ => Shape::Void,
        },
        Type::Record(fields) => st(in_order(fields, inner)
            .into_iter()
            .map(|(_, s)| s)
            .collect()),
        // `{ i64 tag, i64 slot0, ... }`: one slot per payload word of the widest
        // variant, so a two-word payload rides inline, not in a heap box.
        Type::Enum(vs) => st(words(1 + enum_slots_of(vs, types))),
        // On a generator host, `Code` is an opaque `i64` handle into the host's
        // piece arena: the one `Named` that survives `resolve` undeclared.
        Type::Named(n) if crate::ast::is_gen_handle(n) => leaf(Leaf::I64),
        // Unreachable after `resolve` (Named/Union/App/transformers/params reduced
        // away), or an intrinsic the parser did not build. `Err` is the checker's
        // recovery sentinel, and a program
        // with an `Err` has diagnostics and never reaches codegen. An order is
        // a type argument only, and `Elem` of a parameter is substituted away.
        Type::Order(_) | Type::Elem(_) => Shape::Void,
        Type::Named(_)
        | Type::Literal(_)
        | Type::Union(_)
        | Type::App(Head::Decl(_) | Head::Param(_), _)
        | Type::Omit(..)
        | Type::Pick(..)
        | Type::Merge(..)
        | Type::Partial(..)
        | Type::Param(_)
        | Type::Err => Shape::Void,
        // A stored function value: `{ i64 tag, i64 payload }`. The tag selects
        // the named function or lifted lambda; the payload is 0 or a pointer to
        // the malloc'd capture block. `resolve` answers `Fn([], T)` for a
        // `lazy T` field, so the `Lazy` arm is unreachable.
        Type::Fn(..) | Type::Lazy(_) => st(words(2)),
    }
}

/// The shape of a built-in type's header: its declared `parts` in order, the
/// type's inline elements (`inline`) where a part says so, with addresses of
/// width `w`.
fn header(parts: &[LayoutPart], mut inline: Shape, w: Width) -> Shape {
    Shape::Struct(
        (parts.iter())
            .map(|&p| match p {
                LayoutPart::Inline => std::mem::replace(&mut inline, Shape::Void),
                p => part(p, w),
            })
            .collect(),
    )
}

/// The shape of one header part; an `Inline` part holds no bytes of its own.
fn part(p: LayoutPart, w: Width) -> Shape {
    match p {
        LayoutPart::Addr => Shape::Leaf(Leaf::Ptr(w)),
        LayoutPart::Addrs(n) => Shape::Array(n, Box::new(Shape::Leaf(Leaf::Ptr(w)))),
        LayoutPart::One(l) => Shape::Leaf(l),
        LayoutPart::Many(l, n) => Shape::Array(n, Box::new(Shape::Leaf(l))),
        LayoutPart::Inline => Shape::Void,
    }
}

/// The most bytes a scalar, a pointer or a built-in header takes: a `Stream`
/// takes 48, the widest.
const WIDE: u64 = 64;

/// Returns an upper bound on the size of [`shape_of`]`(ty)`'s layout, or
/// `None` where the walk cannot bound it: a transformer, a union no
/// declaration names, a constant left as a parameter, a name it does not
/// hold, or a nesting past 64.
///
/// It allocates nothing, so a pass that measures every local asks it first
/// and builds the layout only past its limit. A record adds 16 bytes of
/// padding per field and at its end; a sum is its tag and at most two words
/// per payload, because [`payload_boxed`] boxes a wider one.
pub fn frame_bound(ty: &Type, types: &dyn Decls) -> Option<u64> {
    bound(ty, types, &Env::Root, 0)
}

/// The type arguments in scope while [`bound`] walks a generic declaration.
enum Env<'a> {
    Root,
    Decl {
        params: &'a [crate::ast::TypeParam],
        args: &'a [crate::ast::Arg],
        up: &'a Env<'a>,
    },
}

/// What a value of the declaration `d` is laid out as: a union of records as
/// the sum of its cases.
fn laid_out(d: &TypeDecl) -> &Type {
    d.sum.as_ref().map_or(&d.base, |c| &c.sum)
}

fn bound(ty: &Type, types: &dyn Decls, env: &Env<'_>, depth: u32) -> Option<u64> {
    if depth > 64 {
        return None;
    }
    let d = depth + 1;
    Some(match ty {
        Type::Param(p) => {
            // A parameter no declaration binds is a generic body's own, which
            // `shape_of` lays out as `Void`.
            let Env::Decl { params, args, up } = env else {
                return Some(WIDE);
            };
            let i = params.iter().position(|t| &t.name == p)?;
            return bound(args.get(i)?.ty()?, types, up, d);
        }
        // An ambient refinement (`String`) is laid out as its base.
        Type::Named(n) if let Some(decl) = crate::prelude::ambient_type(n) => {
            return bound(&decl.base, types, &Env::Root, d);
        }
        Type::Named(n) => {
            let decl = types.decl(n).filter(|t| t.type_params.is_empty())?;
            return bound(laid_out(decl), types, &Env::Root, d);
        }
        Type::App(Head::Decl(n), args) => {
            let decl = types.decl(n)?;
            let env = Env::Decl {
                params: &decl.type_params,
                args,
                up: env,
            };
            return bound(laid_out(decl), types, &env, d);
        }
        Type::App(Head::Intrinsic(Intrinsic::ArrayN | Intrinsic::BoundedArray), _) => {
            let (_, inner, n) = ty.as_inline()?;
            (n as u64)
                .saturating_mul(bound(inner, types, env, d)?)
                .saturating_add(WIDE)
        }
        Type::Record(fs) => fs.iter().try_fold(16u64, |s, f| {
            Some(
                s.saturating_add(bound(&f.ty, types, env, d)?)
                    .saturating_add(16),
            )
        })?,
        Type::Enum(vs) => 8 + 16 * vs.iter().map(|v| v.payload.len() as u64).max().unwrap_or(0),
        Type::Literal(_)
        | Type::Union(_)
        | Type::Omit(..)
        | Type::Pick(..)
        | Type::Merge(..)
        | Type::Partial(..) => return None,
        _ => WIDE,
    })
}

/// The layout of each header of [`layouts::NAMED`] with addresses of width `w`,
/// measured once: the core builder asks once per header access in std.
fn headers(w: Width) -> &'static [Layout] {
    static HEADERS: [OnceLock<Vec<Layout>>; 2] = [const { OnceLock::new() }; 2];
    HEADERS[w as usize].get_or_init(|| {
        (layouts::NAMED.iter())
            .map(|(_, _, parts)| header(parts, Shape::Void, w).layout())
            .collect::<Result<_, _>>()
            .expect("a header of a few words fits in a u32")
    })
}

/// The offset in bytes and the part of the header field `path`, `"Type.field"` as
/// [`layouts::NAMED`] names it, from the address a value of the type holds;
/// `None` for a name the table does not hold.
pub fn header_part(path: &str, w: Width) -> Option<(u32, LayoutPart)> {
    let (ty, field) = path.split_once('.')?;
    let t = layouts::NAMED.iter().position(|(n, ..)| *n == ty)?;
    let (_, names, parts) = layouts::NAMED[t];
    let i = names.iter().position(|n| *n == field)?;
    Some((headers(w)[t].fields[i], parts[i]))
}

/// The bytes of the fields of the type `ty` of [`layouts::NAMED`].
pub fn header_size(ty: &str, w: Width) -> Option<u32> {
    let t = layouts::NAMED.iter().position(|(n, ..)| *n == ty)?;
    Some(headers(w)[t].size)
}

/// The header of an `Array`'s heap block: `len` and `cap` at the offsets
/// [`layouts::array`] indexes. The elements start at the header's size.
pub fn array_block() -> &'static Layout {
    static BLOCK: OnceLock<Layout> = OnceLock::new();
    BLOCK.get_or_init(|| {
        // It holds no address.
        header(layouts::array::PARTS, Shape::Void, Width::W32)
            .layout()
            .expect("two words fit in a u32")
    })
}

/// A record's fields with their shapes, in memory order: descending alignment, then name.
/// The order is a function of the field set, so two record types with the same fields share
/// one layout whatever order each declares, and a value crosses between them with no
/// instruction (`language.md`: they are interchangeable). No member pads before another. A record
/// that another language declares keeps its order, and no other type fits it.
pub fn in_layout_order<'a>(fields: &'a [Field], types: &dyn Decls) -> Vec<(&'a Field, Shape)> {
    in_order(fields, &mut |t| shape_of(t, types))
}

fn in_order<'a>(
    fields: &'a [Field],
    inner: &mut dyn FnMut(&Type) -> Shape,
) -> Vec<(&'a Field, Shape)> {
    let mut members: Vec<_> = fields.iter().map(|f| (f, inner(&f.ty))).collect();
    if crate::foreign::is_placed(fields) {
        return members;
    }
    members.sort_by(|(f, s), (g, t)| t.align().cmp(&s.align()).then_with(|| f.name.cmp(&g.name)));
    members
}

/// The slots one variant's payloads occupy, laid out consecutively.
fn variant_slots_of(payload: &[Type], types: &dyn Decls) -> usize {
    payload.iter().map(|p| payload_words(p, types)).sum()
}

/// A sum's slot count: the widest variant's.
fn enum_slots_of(vs: &[EnumVariant], types: &dyn Decls) -> usize {
    vs.iter()
        .map(|v| variant_slots_of(&v.payload, types))
        .max()
        .unwrap_or(0)
}

/// How many `i64` slots a payload of type `t` rides in inside a sum: two for a stored `fn`, a `lazy` and a record of two words,
/// one for anything else, boxed if wider. Structural rather than asking
/// [`shape_of`], which would loop on `type R = { a: Int64, b: Option<R> }`.
pub fn payload_words(ty: &Type, types: &dyn Decls) -> usize {
    let word = |t: &Type| matches!(*resolved(t, types), Type::Int | Type::IntN { bits: 64, .. });
    match &*resolved(ty, types) {
        Type::Fn(..) | Type::Lazy(_) => 2,
        Type::Record(fs) if fs.len() == 2 && fs.iter().all(|f| word(&f.ty)) => 2,
        _ => 1,
    }
}

/// Whether a sum payload of type `t` travels boxed, so the sum owns a heap
/// block per live payload. `Code` answers boxed although the emitter puts it
/// in the word: a release row that frees nothing.
pub fn payload_boxed(ty: &Type, types: &dyn Decls) -> bool {
    if payload_words(ty, types) == 2 {
        return false;
    }
    let t = resolved(ty, types);
    !t.is_string()
        && !matches!(
            *t,
            Type::Int
                | Type::IntN { bits: 64, .. }
                | Type::Bool
                | Type::Unit
                | Type::Never
                | Type::Param(_)
                | Type::App(Head::Param(_), _)
        )
}

/// One rung of the boundary ladder: how a value crosses into a declared type.
/// [`coerce_plan`] picks the rung and the emitter's `coerce` takes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Rung {
    /// A `Never` reaching a boundary: the `panic` already left, so
    /// there is no value to reconcile.
    Never,
    /// A refined named type: coerce into the base, then run its `where`
    /// predicate. The base crossing is a rung of its own, at its own pair.
    Validate,
    /// A function value between `fn`-typed spellings: a re-tag, no instruction.
    FnRetag,
    /// A fixed array whose ELEMENT type changes: element by element, so each
    /// element crosses its own boundary (and validates, if it has one).
    Elementwise,
    /// A fixed array into the growable `{ptr,len,cap}` triple.
    Heapify,
    /// A fixed array into a `BoundedArray`'s inline buffer.
    Inline,
    /// An integer resize: truncate, extend, or renormalise.
    Resize,
    /// Across the int/float line, or between the two float widths.
    FloatCross,
    /// A borrowed record read as a differently shaped record: its fields copied,
    /// owning nothing. An owned wider record is rebuilt by the core (`vyrn_lower::core::Builder::fit`).
    Rebuild,
    /// A borrowed record read as a case of a union of records: the tag, then
    /// its fields, owning nothing. So is a borrowed value in an `any P`. An owned record is moved by the core
    /// (`vyrn_lower::core::Builder::into_union`), as is an owned [`Rung::Retag`].
    Case,
    /// A borrowed sum read as one with more cases: its tag renumbered.
    Retag,
    /// One sum at another shape of itself: the same variant names, a different
    /// slot count (`Validation<Unit>` and `Validation<Point>`, or a bare `None`
    /// built at the narrowest `Option`). The tag and the shared slots move; the
    /// rest is zero.
    Reshape,
    /// The bits are already right.
    Identity,
    /// No rung handles this pair.
    Refuse,
}

/// The variant names of a sum in tag order, or `None` for any other type.
/// [`coerce_plan`] compares them to decide whether two sums are one sum.
fn sum_variants(ty: &Type) -> Option<Vec<String>> {
    match ty {
        Type::Enum(vs) => Some(vs.iter().map(|v| v.name.clone()).collect()),
        _ => None,
    }
}

/// The rung a value crossing from `from` into `to` takes.
///
/// The interpreter's `coerce` has no `from`, so it is not held to this plan.
/// The middle rungs' guards are disjoint except for an integer pair that shares
/// one leaf (`I8` for `Int8` and `UInt8`), which is why the resize comes before
/// [`Rung::Identity`]. Equal shapes are one representation, so the rungs that
/// move bytes unchanged test shape equality. Every vector shares `V128`:
/// the checker, not this plan, keeps a `Simd<Float32, 4>` out of a `Simd<Float64, 2>`.
pub fn coerce_plan(from: &Type, to: &Type, types: &QuickMap<String, TypeDecl>) -> Rung {
    let (rf, rt) = (resolved(from, types), resolved(to, types));
    // Integers compare by resolved spelling: `Int` and `Int64` are one type,
    // and that pair needs no rung.
    let num = |t: &Type| matches!(t, Type::Int | Type::IntN { .. });
    let flt = |t: &Type| matches!(t, Type::Float | Type::Float32);
    if matches!(from, Type::Never) {
        return Rung::Never;
    }
    if validation_required(from, to, types).is_some() {
        return Rung::Validate;
    }
    if num(&rf) && num(&rt) && rf != rt {
        return Rung::Resize;
    }
    if (flt(&rf) || flt(&rt)) && (num(&rf) || num(&rt) || flt(&rf) && flt(&rt)) && rf != rt {
        return Rung::FloatCross;
    }
    if matches!(*rf, Type::Fn(..)) && matches!(*rt, Type::Fn(..)) {
        return Rung::FnRetag;
    }
    match (rf.as_inline(), rt.as_inline(), rt.array_of()) {
        (Some((Intrinsic::ArrayN, fi, fnn)), Some((Intrinsic::ArrayN, ti, tn)), _)
            if fi != ti && fnn == tn =>
        {
            return Rung::Elementwise
        }
        (Some((Intrinsic::ArrayN, fi, _)), _, Some(ti))
            if fi == ti || shape_of(fi, types) == shape_of(ti, types) =>
        {
            return Rung::Heapify
        }
        (Some((Intrinsic::ArrayN, fi, len)), Some((Intrinsic::BoundedArray, ti, n)), _)
            if shape_of(fi, types) == shape_of(ti, types) && len <= n =>
        {
            return Rung::Inline
        }
        _ => {}
    }
    // Before the shapes, which say nothing of which case a tag names.
    if crate::types::is_union(to, types) {
        if crate::any::case(from, to, types).is_some() {
            return Rung::Case;
        }
        match (sum_variants(&rf), sum_variants(&rt)) {
            (Some(a), Some(b)) if a != b => {
                return match a.iter().all(|c| b.contains(c)) {
                    true => Rung::Retag,
                    false => Rung::Refuse,
                }
            }
            (None, Some(b)) if matches!(*rf, Type::Record(_)) => {
                return match crate::types::decl_name(from) {
                    Some(n) if b.iter().any(|c| c == n) => Rung::Case,
                    _ => Rung::Refuse,
                }
            }
            _ => {}
        }
    }
    if shape_of(from, types) == shape_of(to, types) {
        return Rung::Identity;
    }
    // Two shapes of one sum. The variant names decide, so a generic enum at two
    // instantiations qualifies and two different enums of one width do not.
    if let (Some(a), Some(b)) = (sum_variants(&rf), sum_variants(&rt)) {
        if a == b {
            return Rung::Reshape;
        }
    }
    match (record_fields(&rf, types), record_fields(&rt, types)) {
        (Some(_), Some(_)) => Rung::Rebuild,
        _ => Rung::Refuse,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A header part no layout states is a call the emitter refuses where a program
    /// reaches it; every part the modules over `std/runtime/memory` name is a field, and every
    /// type whose fields they measure is one.
    #[test]
    fn every_field_name_of_the_runtime_has_an_offset() {
        let mut fields = 0;
        for module in ["runtime", "allocators", "parallel", "parallel/turns"] {
            let root = env!("CARGO_MANIFEST_DIR");
            let path = format!("{root}/../../std/{module}.vyrn");
            let src = std::fs::read_to_string(path).expect("a std module");
            let literal = |s: &str| s.split_once('"').map(|(f, _)| f.to_string());
            for s in src.split("fieldBytes(\"").skip(1) {
                let ty = literal(s).expect("a literal ends");
                assert!(
                    header_size(&ty, Width::W32).is_some(),
                    "`{ty}` states no fields"
                );
            }
            for f in (src.split("At(").skip(1))
                .filter_map(|s| s.split_once(", \"").and_then(|(_, s)| literal(s)))
                .filter(|f| f.contains('.') && !f.contains(' '))
            {
                assert!(
                    header_part(&f, Width::W32).is_some(),
                    "`{f}` names no header field"
                );
                fields += 1;
            }
        }
        assert!(fields > 150, "{fields} literals");
        assert_eq!(
            header_part("Array.cap", Width::W32),
            Some((8, LayoutPart::One(Leaf::I64)))
        );
    }

    /// Written out rather than derived, so a change to `shape_of` or to the
    /// layout arithmetic has to disagree with numbers a person wrote down.
    #[test]
    fn each_runtime_shape_has_the_layout_written_down() {
        let types: QuickMap<String, TypeDecl> = QuickMap::default();
        let rec = |fs: &[Type]| {
            Type::Record(
                fs.iter()
                    .enumerate()
                    .map(|(i, t)| Field {
                        name: format!("f{i}"),
                        ty: t.clone(),
                        placed: false,
                    })
                    .collect(),
            )
        };
        let int = |bits, signed| Type::IntN { bits, signed };
        let u8t = int(8, false);
        let fn0 = || Type::Fn(Vec::new(), Box::new(Type::Int));
        let cases: Vec<(Type, u32, u32, &[u32])> = vec![
            (Type::Int, 8, 8, &[]),
            (int(32, true), 4, 4, &[]),
            (int(16, true), 2, 2, &[]),
            (u8t.clone(), 1, 1, &[]),
            (Type::Bool, 1, 1, &[]),
            (Type::Float, 8, 8, &[]),
            (Type::Float32, 4, 4, &[]),
            (Type::string(), 4, 4, &[]),
            (Type::simd(Type::Float32, 4), 16, 16, &[]),
            (Type::Unit, 0, 1, &[]),
            // The built-in sums: an `i64` tag plus one slot per payload word.
            (Type::option(Type::Int), 16, 8, &[0, 8]),
            (Type::result(Type::Int, Type::string()), 16, 8, &[0, 8]),
            (Type::option(fn0()), 24, 8, &[0, 8, 16]),
            // One word: the address of its block.
            (Type::array(Type::string()), 4, 4, &[]),
            (Type::stream(Type::Int), 48, 8, &[0, 8, 16, 24, 32, 40]),
            // The trailing index pointer pads the size to 32, not 28.
            (
                Type::map(Type::string(), Type::Int),
                32,
                8,
                &[0, 4, 8, 16, 20, 24],
            ),
            (fn0(), 16, 8, &[0, 8]),
            (rec(&[]), 0, 1, &[]),
            // Descending alignment, then name: f2, f4, f1, f0, f3, with no hole.
            (
                rec(&[
                    Type::Bool,
                    Type::string(),
                    Type::Int,
                    u8t.clone(),
                    Type::Float,
                ]),
                24,
                8,
                &[0, 8, 16, 20, 21],
            ),
            // The vector goes first; the byte after it pads the size to 32.
            (
                rec(&[u8t.clone(), Type::simd(Type::Float, 2)]),
                32,
                16,
                &[0, 16],
            ),
            (
                Type::inline(Intrinsic::ArrayN, Type::simd(crate::types::INT32, 4), 3),
                48,
                16,
                &[],
            ),
            (Type::inline(Intrinsic::ArrayN, Type::Int, 4), 32, 8, &[]),
            (Type::inline(Intrinsic::ArrayN, u8t.clone(), 3), 3, 1, &[]),
            (
                Type::inline(Intrinsic::BoundedArray, Type::Int, 4),
                40,
                8,
                &[0, 8],
            ),
            // The slots end at 11, and the tail pads to 16.
            (
                Type::inline(Intrinsic::BoundedArray, u8t, 3),
                16,
                8,
                &[0, 8],
            ),
            (
                Type::inline(Intrinsic::BoundedArray, Type::string(), 2),
                16,
                8,
                &[0, 8],
            ),
        ];
        for (ty, size, align, fields) in cases {
            let l = shape_of(&ty, &types).layout().unwrap();
            assert_eq!(
                (l.size, l.align, &l.fields[..]),
                (size, align, fields),
                "the layout of `{ty}`"
            );
        }
    }

    /// Two record types with one field set lay their fields out in one order.
    #[test]
    fn a_record_layout_ignores_the_declared_field_order() {
        let types = QuickMap::default();
        let f = |name: &str, ty: Type| Field {
            name: name.into(),
            ty,
            placed: false,
        };
        let a = [
            f("b", Type::Bool),
            f("x", Type::Int),
            f("y", Type::string()),
        ];
        let b = [
            f("y", Type::string()),
            f("x", Type::Int),
            f("b", Type::Bool),
        ];
        let names = |fs: &[Field]| -> Vec<String> {
            let order = in_layout_order(fs, &types);
            order.into_iter().map(|(f, _)| f.name.clone()).collect()
        };
        assert_eq!(names(&a), ["x", "y", "b"]);
        assert_eq!(names(&b), ["x", "y", "b"]);
    }

    /// `536870912 * 8` is 2^32, which wraps to zero: a 4 GiB array that would
    /// pass the frame limit as needing no bytes.
    #[test]
    fn a_shape_past_four_gigabytes_is_refused_rather_than_wrapped() {
        let types = QuickMap::default();
        let i64s = |n| Type::inline(Intrinsic::ArrayN, Type::Int, n);
        let byte = Type::IntN {
            bits: 8,
            signed: true,
        };
        let field = |name: &str, ty| Field {
            name: name.into(),
            ty,
            placed: false,
        };
        for (ty, wrapped) in [
            (i64s(600_000_000), 505_032_704u64),
            (i64s(536_870_912), 0),
            (
                Type::inline(Intrinsic::ArrayN, i64s(100_000), 100_000),
                2_690_588_672,
            ),
            (
                Type::Record(vec![field("b", byte), field("a", i64s(600_000_000))]),
                505_032_712,
            ),
        ] {
            let e = shape_of(&ty, &types)
                .layout()
                .expect_err(&format!("`{ty}` wrapped to {wrapped} instead"));
            assert!(
                e.contains("bytes, past the 4294967295 one shape may occupy")
                    && e.contains("belongs on the heap as `Array<T>`"),
                "`{ty}`: {e}"
            );
        }
        // The largest shape that fits keeps its exact size.
        let l = shape_of(&i64s(536_870_911), &types).layout().unwrap();
        assert_eq!(l.size, 4_294_967_288);
    }

    /// One `Type` per variant of the type enum. [`Type::VARIANTS`] and the
    /// exhaustive match in [`Type::variant_name`] hold it complete.
    fn layout_seeds() -> Vec<Type> {
        let b = |t: Type| Box::new(t);
        vec![
            Type::Int,
            Type::IntN {
                bits: 8,
                signed: false,
            },
            Type::IntN {
                bits: 16,
                signed: true,
            },
            Type::IntN {
                bits: 32,
                signed: true,
            },
            Type::Float,
            Type::Float32,
            Type::simd(Type::Float32, 4),
            Type::simd(crate::types::INT32, 4),
            Type::simd(Type::Float, 2),
            Type::simd(Type::Bool, 4),
            Type::simd(Type::Bool, 2),
            Type::Bool,
            Type::string(),
            Type::Unit,
            Type::Named("Nowhere".into()),
            Type::Literal(Box::new(crate::ast::Literal::Int(404))),
            Type::Union(vec![Type::Named("Nowhere".into())]),
            Type::Record(Vec::new()),
            Type::Omit(b(Type::Record(Vec::new())), vec!["f".into()]),
            Type::Pick(b(Type::Record(Vec::new())), vec!["f".into()]),
            Type::Merge(b(Type::Record(Vec::new())), b(Type::Record(Vec::new()))),
            Type::Partial(b(Type::Record(Vec::new()))),
            Type::Enum(Vec::new()),
            Type::Param("T".into()),
            Type::app("Box", [Type::Int]),
            Type::array(Type::Int),
            Type::inline(Intrinsic::ArrayN, Type::Int, 4),
            Type::inline(Intrinsic::BoundedArray, Type::Int, 3),
            Type::map(Type::string(), Type::Int),
            Type::stream(Type::Int),
            Type::task(Type::Int),
            Type::Fn(vec![Type::Int], b(Type::Unit)),
            Type::Lazy(b(Type::Int)),
            Type::Never,
            Type::Err,
            Type::Order(Box::new(
                crate::order::Order::asc(Type::Int, &[], &QuickMap::<String, TypeDecl>::default())
                    .expect("an integer orders by its value"),
            )),
            Type::Elem(b(Type::Param("O".into()))),
        ]
    }

    /// Three wrappers per type that [`grow`] lacks: a one-field record (the
    /// member's alignment), an `i8`-then-`t` record (the hole in front of it),
    /// and a one-payload enum.
    fn in_records(ts: &[Type]) -> Vec<Type> {
        let field = |n: &str, x: &Type| Field {
            name: n.into(),
            ty: x.clone(),
            placed: false,
        };
        let byte = Type::IntN {
            bits: 8,
            signed: true,
        };
        ts.iter()
            .flat_map(|t| {
                [
                    Type::Record(vec![field("a", t)]),
                    Type::Record(vec![field("n", &byte), field("a", t)]),
                    Type::Enum(vec![EnumVariant {
                        name: "V".into(),
                        payload: vec![t.clone()],
                    }]),
                ]
            })
            .collect()
    }

    /// Every composite shape, over the types it is given: containers, both
    /// generic applications, function types of three arities, and the sized
    /// containers at two capacities.
    fn grow(base: &[Type], pairs: &[Type]) -> Vec<Type> {
        let mut out = Vec::new();
        for t in base {
            let b = || Box::new(t.clone());
            out.extend([
                Type::option(t.clone()),
                Type::array(t.clone()),
                Type::stream(t.clone()),
                Type::Lazy(b()),
                Type::inline(Intrinsic::ArrayN, t.clone(), 4),
                Type::inline(Intrinsic::ArrayN, t.clone(), 8),
                Type::inline(Intrinsic::BoundedArray, t.clone(), 4),
                Type::inline(Intrinsic::BoundedArray, t.clone(), 8),
                Type::app("P", [t.clone()]),
                Type::app("Q", [t.clone()]),
                Type::Fn(vec![], b()),
                Type::Fn(vec![t.clone()], Box::new(Type::Unit)),
            ]);
        }
        for a in pairs {
            for c in pairs {
                out.extend([
                    Type::result(a.clone(), c.clone()),
                    Type::map(a.clone(), c.clone()),
                    Type::app("P", [a.clone(), c.clone()]),
                    Type::Fn(vec![a.clone(), c.clone()], Box::new(Type::Unit)),
                    Type::Fn(vec![a.clone()], Box::new(c.clone())),
                ]);
            }
        }
        out
    }

    /// Over a few thousand type trees built from [`layout_seeds`] by [`grow`]
    /// and [`in_records`]: every tree has a padded layout, and every [`Leaf`]
    /// is some tree's, so no leaf is dead.
    #[test]
    fn every_type_has_a_padded_layout_and_every_leaf_is_reached() {
        let types = QuickMap::default();
        let seeds = layout_seeds();
        // `variant_name` is exhaustive, so a new variant stops this file
        // compiling; `VARIANTS` makes a named but unseeded variant fail the test.
        let seeded: std::collections::BTreeSet<&str> =
            seeds.iter().map(|t| t.variant_name()).collect();
        for v in Type::VARIANTS {
            assert!(seeded.contains(v), "no seed for Type::{v}");
        }
        assert!(
            seeded.iter().all(|s| Type::VARIANTS.contains(s)),
            "a seed names a variant Type::VARIANTS does not list"
        );
        let d1 = grow(&seeds, &seeds[..8]);
        let d2 = grow(&d1[..200], &d1[..20]);
        let all: Vec<Type> = seeds
            .iter()
            .chain(d1.iter())
            .chain(d2.iter())
            .chain(in_records(&seeds).iter())
            .chain(in_records(&d1[..60]).iter())
            .cloned()
            .collect();

        // Exhaustive, so a new leaf has to be given a slot here.
        let slot = |l: Leaf| match l {
            Leaf::I1 => 0,
            Leaf::I8 => 1,
            Leaf::I16 => 2,
            Leaf::I32 => 3,
            Leaf::I64 => 4,
            Leaf::Ptr(_) => 5,
            Leaf::F32 => 6,
            Leaf::F64 => 7,
            Leaf::V128 => 8,
        };
        fn leaves(s: &Shape, out: &mut dyn FnMut(Leaf)) {
            match s {
                Shape::Void => {}
                Shape::Leaf(l) => out(*l),
                Shape::Struct(ms) => ms.iter().for_each(|m| leaves(m, out)),
                Shape::Array(_, e) => leaves(e, out),
            }
        }
        let mut reached = [false; 9];
        for ty in &all {
            let s = shape_of(ty, &types);
            let l = s
                .layout()
                .unwrap_or_else(|e| panic!("`{ty}` has no layout: {e}"));
            assert!(l.align.is_power_of_two(), "`{ty}`: align {}", l.align);
            assert_eq!(l.size % l.align, 0, "`{ty}`: size {} is not padded", l.size);
            leaves(&s, &mut |l| reached[slot(l)] = true);
        }
        assert_eq!(reached, [true; 9], "a leaf no type reaches");
        assert!(all.len() > 4_000, "the corpus shrank to {}", all.len());
    }

    /// Over the trees of the test above and a generic record nested twelve
    /// deep: where [`frame_bound`] answers, the layout is no larger.
    #[test]
    fn the_frame_bound_is_never_below_the_layout() {
        let toks = crate::lexer::lex("type P<T> = { a: T, b: T }").expect("lex");
        let decl = crate::parser::parse(toks)
            .expect("parse")
            .type_decls
            .remove(0);
        let types = QuickMap::from_iter([(decl.name.clone(), decl)]);
        let nested = (0..12).fold(
            Type::IntN {
                bits: 8,
                signed: true,
            },
            |t, _| Type::app("P", [t]),
        );
        let seeds = layout_seeds();
        let d1 = grow(&seeds, &seeds[..8]);
        let wrapped = in_records(&d1[..60]);
        let all = (seeds.iter().chain(&d1).chain(&wrapped)).chain([&nested]);
        let mut bounded = 0;
        for ty in all {
            let Some(b) = frame_bound(ty, &types) else {
                continue;
            };
            let l = shape_of(ty, &types).layout().unwrap();
            assert!(
                u64::from(l.size) <= b,
                "`{ty}`: size {} past bound {b}",
                l.size
            );
            bounded += 1;
        }
        assert!(bounded > 800, "{bounded} trees bounded");
        assert!(frame_bound(&nested, &types).is_some());
    }
}
