# Const generics and higher-kinded types: one kind system

Checked against main at cbe254f on 2026-12-17. The work this design leaves open is in `docs/backlog.md`, section "Const generics, higher-kinded and value types", with the file or command that shows each item open. The text below is the design as written; its counts and line numbers are those of its own date.

Tags: [V] read in code or docs, [G] guess. Nothing was built or run. Counts are grep counts over compiler/ (excluding target/) and the corpus (examples, std, site, tests) on main 1e357c33c.

Decided by the user on 2026-12-09: HKT now (reopens decisions.md line 12); const generics next (replaces line 54) and first; run-time values in types allowed (reopens line 48 and line 309, "a branded index ... is rejected"), staged after const generics (section 5). SmallArray's capacity is a UInt32 with no clause.

## 1. Data model

Today [V]: Type::App(String, Vec<Type>) (70 uses, 17 files) beside Array (132 uses), Map (94), ArrayN (82), SmallArray (79), Stream (52), Task (26), ConstInt (13) and five SIMD variants (123). Type parameters are Vec<String> with a bounds map; a substitution is HashMap<String, Type>; an instance is keyed by Vec<Type> (vyrn_lower::Instance). Option and Result resolve to Type::Enum, their head recovered by sums::of_variants.

New, in vyrn_frontend::ast, owned by the AST:

```rust
pub enum Kind { Type, Const(ConstTy), Value(Type), Ctor }   // Ctor is Type -> Type: one hole
pub enum ConstTy { Int { bits: u8, signed: bool }, Bool, Enum(DeclName) }

pub struct TypeParam {
    pub name: String,
    pub kind: Kind,                 // final after the loader's resolve; see below
    pub bounds: Vec<String>,        // protocols; empty for a const parameter
    pub clause: Option<Expr>,       // `where` over `value`, const parameters only
    pub default: Option<Arg>,       // trailing parameters only
}

pub enum Head { Decl(DeclName), Intrinsic(Intrinsic) }
pub enum Intrinsic { Array, ArrayN, SmallArray, Map, Stream, Task, F32x4, I32x4, F64x2, Mask32x4, Mask64x2 }

pub enum Arg { Type(Type), Const(Norm<ConstAtom>), Value(Norm<Place>) }

/// A term in normal form: a sum of monomials over atoms with i128
/// coefficients, terms sorted. Built only by Norm::of, so structural
/// equality is the equality section 3 decides.
pub struct Norm<A> { terms: Vec<(Vec<Atom<A>>, i128)>, c: Const }
pub enum Atom<A> { Leaf(A), Div(Box<Norm<A>>, Box<Norm<A>>), Rem(..), Min(Vec<Norm<A>>), Max(Vec<Norm<A>>) }
pub enum ConstAtom { Param(String), Assoc(String, String) }
/// A run-time name: a read parameter, an immutable binding, `self` or a
/// sibling field, with a field path and an optional `.length`.
pub struct Place { root: String, path: Vec<String>, length: bool }
pub enum Const { Int(i128, IntTy), Bool(bool), Variant(DeclName, u32) }

// In Type:
App(Head, Vec<Arg>),            // replaces App(String, ..) and the 11 per-constructor variants
Apply(String, Box<Type>),       // F<A>: a Ctor parameter applied to exactly one type
```

Deleted: Type::ConstInt, ArrayN, SmallArray, Array, Map, Stream, Task, the five SIMD variants, and App's String head. Type::Param stays for kind Type.

The substitution and the instance key become one binding type, in vyrn_frontend::types:

```rust
pub enum Bound { Type(Type), Const(Const), Ctor(Ctor) }
/// A head with one argument left open: Result<_, E> is before [], after [E].
pub struct Ctor { head: Head, before: Vec<Arg>, after: Vec<Arg> }
```

Unrepresentable: an integer as a type (Const lives only in Arg); a run-time name in a const slot (ConstAtom has no Place); a Ctor parameter with zero or two arguments (Apply holds one); a constructor with two holes or none; a Ctor as an App argument (no `Wrap<Option>` in v1); two spellings of one const term (Norm exists only in normal form, so derived PartialEq is semantic equality). Checked at one place instead: App arity and slot kinds, in a new kinds::check in the loader's resolve. TypeParam.kind is written there, because `<E: Endian>` (const enum) and `<T: Show>` (protocol bound) differ only by what the name resolves to; no pass before the resolve reads kind, and both ends say so.

Instance.type_args becomes Vec<Bound>, every Const concrete and every Ctor applied away; a Value argument is erased to its base before monomorphization, so no instance exists per name, and no Apply, Param or Atom reaches the kernel.

## 2. Surface syntax

Every form reuses existing syntax: `<..>` binders, `:` bounds, `where` over `value`, module `let`. No new keyword.

Const parameters. A binder bounded by an integer type, Bool or a fieldless enum is a const parameter; a clause bounds it; a default trails.

```vyrn
type Pool<T, N: UInt32 = 64> = { slots: Array<Option<T>, N>, free: Int64 } where N >= 1
type Mat<R: UInt32, C: UInt32> = { cells: Array<Float64, R * C> }
type Codec<E: Endian> = { buf: Array<UInt8> }    // E is Little or Big

impl<T, N: UInt32> SmallArray<T, N> {
    intrinsic fn push(self, v: consume T) -> SmallArray<T, N> where value.length == self.length + 1
    intrinsic fn toArray(self) -> Array<T>
    static fn new() -> SmallArray<T, N>      // [G] spelling: today a static is a fn without self
}

fn concat<T, N: UInt32, M: UInt32>(a: consume Array<T, N>, b: consume Array<T, M>) -> Array<T, N + M>
fn append<T, N: UInt32>(a: consume Array<T, N>, x: consume T) -> Array<T, N + 1>
fn mul<R: UInt32, K: UInt32, C: UInt32>(a: Mat<R, K>, b: Mat<K, C>) -> Mat<R, C>
fn rows<R: UInt32, C: UInt32>(m: Mat<R, C>) -> UInt32 { return R }   // a value in a body

let buf: SmallArray<Int64, 8> = SmallArray.new()                  // N from the expected type
let p: Pool<String> = newPool()                                    // N = 64 by default
```

A const argument is a literal, a const parameter, a module `let` consteval folds, a variant (program-unique names [V]), `B.SIZE`, or `+ - * / %`, `min`, `max` over those. A comparison inside `<..>` is refused, so `>` never closes ambiguously. `Array<T, N>` keeps its spelling, read as Intrinsic::ArrayN in parser::named_type as today [V]; a rename would break 92 uses in 17 files [V].

Associated constants are a protocol `let`:

```vyrn
protocol Block { let SIZE: Int64 }
impl Block for Aes128 { let SIZE: Int64 = 16 }
fn pad<B: Block>(x: Array<UInt8>) -> Array<UInt8, B.SIZE> { .. }   // B.SIZE is also a value
```

Constructor protocols. A protocol whose member writes `Self<..>` is a constructor protocol; every member must type its receiver `Self<X>`, or have no receiver (a static member, called `F.wrap(x)`). A constructor parameter is written `F<_>`, the same hole an impl head writes, so its kind is syntactic.

```vyrn
protocol Mappable { fn map<A, B>(consume self: Self<A>, f: fn(A) -> B) -> Self<B> }
protocol Filterable { fn filter<A>(consume self: Self<A>, keep: fn(A) -> Bool) -> Self<A> }
protocol Foldable { fn fold<A, B>(consume self: Self<A>, init: consume B, f: fn(B, A) -> B) -> B }
protocol Zip {
    fn wrap<A>(x: consume A) -> Self<A>
    fn zipWith<A, B, C>(consume self: Self<A>, other: consume Self<B>, f: fn(A, B) -> C) -> Self<C>
}
protocol Chain { fn andThen<A, B>(consume self: Self<A>, f: fn(A) -> Self<B>) -> Self<B> }
protocol Traverse {
    fn traverse<G<_>: Zip, A, B>(consume self: Self<A>, f: fn(A) -> G<B>) -> G<Self<B>>
}
```

Zip with Mappable is an applicative, Zip with Chain a monad. Validation is Zip and not Chain, so `traverse` into Validation collects every Issue of a form, the prelude's purpose for it [V prelude.vyrn]. An impl names the head with one hole, one spelling: `impl Mappable for Array` is refused with the fix `Array<_>`, because Result's hole is not last.

```vyrn
impl Mappable for Option<_> {
    fn map<A, B>(consume self: Option<A>, f: fn(A) -> B) -> Option<B> {
        return match self { None => None, Some(x) => Some(f(x)) }
    }
}
impl<E> Mappable for Result<_, E> { .. }
impl<K> Mappable for Map<K, _> { .. }
impl<N: UInt32> Mappable for SmallArray<_, N> { .. }     // both features at once
impl Mappable for Array<_> {
    fn map<A, B>(self: Array<A>, f: fn(A) -> B) -> Array<B> where value.length == self.length { .. }
}
impl Mappable for Tree<_> { .. }                        // a user container
```

Use:

```vyrn
fn double<F<_>: Mappable>(xs: consume F<Int64>) -> F<Int64> { return xs.map(x -> x * 2) }
double(Some(4)); double([1, 2]); double(fromArray([1, 2]))
fn parseAll(fields: Array<String>) -> Validation<Array<Int64>> { return fields.traverse(parseField) }
```

What std states once. The protocols go in the prelude, so every `xs.map(f)` resolves without an import. Today [V]: Array has inherent map, filter, fold, any, all; Stream has free map and filter; Option, Result, Map, SmallArray and Slots have none. HKT deletes no body, since each container keeps its own loop. It moves 5 declarations into impls, gives every container one vocabulary, and makes generic code (double, traverse, a sum over Foldable) writable once. any and all stay Array members: over fold they lose the early exit. Stream's members break `map(s, f)`: 4 imports and at most 22 call sites [V grep].

## 3. Checking

Kind checking. kinds::check checks arity, slot kinds, default placement and that only a Ctor parameter takes a constructor protocol bound. It fills defaults, so an App always has full arity: `Pool<String>` prints `Pool<String, 64>`.

Const arithmetic. Int kinds only, one integer type per operation, no widening. Norm::of folds constants, merges like monomials, distributes `*` over `+`, sorts and dedups min and max arguments, and rewrites `x / 1` and `x % 1`. Polynomial identity over the integers is complete for `+ - *` [G: standard]. It cannot equate what needs an order fact: `(2 * N) / 2` and N, `min(N, N + 1)` and N; `N / 2 + N / 2` and N differ for odd N, so the refusal is right. Unequal forms are a mismatch with one sentence. canon does not fit: it is in vyrn-lower, decides Boolean structure under a 16-atom budget, and no pass reads it [V canon.rs]; facts::Lin is linear and keyed by lowering names [V]. Norm is about 200 lines [G].

Concrete values: each instance's Norms evaluate after substitution. A type does not wrap: a result outside the parameter's integer type, a division or remainder by zero, or a broken declaration clause refuses the instantiation at the call that made it. Monomorphization runs under `vyrn check` (decisions.md line 275) [V], so check refuses what build would.

Inference: arguments, then the expected type, then defaults; a disagreement is ParamConflict [V]. The expected-type step exists for a parameter no argument mentions [V checker.rs] and widens to const and Ctor parameters. A const parameter is solved only where it stands alone in a slot, so there is no equation solving.

Constructor inference. Against `F<B>` with `F<_>: P`: find the actual type's head (an App head, a sum by sums::of_variants, an alias resolved first), take the one impl of P for it (decisions.md line 81 [V]), and its hole fixes F and B. A structural record has no head and needs an annotation.

Coherence: unchanged; impls stay keyed by head, and two holes for one head collide as ImplHeadCollides [V].

Ownership. The protocol states the strongest demand; an impl may demand less (read or modify where it says consume). Stream is linear, so map consumes; Array's map reads, and existing programs keep `xs`. Today an impl matches the member's capabilities exactly [V checker.rs]. The weakening is sound because a generic body is judged per instance (decisions.md line 192) [V]. A concrete call must then read the impl's capabilities, not MethodSig.param_caps [G: where movecheck reads them is unread].

Effects. Nothing new: a member call has its instance's effects (decisions.md line 244) [V].

Where clauses. A program's protocol member carries none (ProtocolClause) [V]; an impl member may, as Length's do [V]. A call through a bound reads the member's clause, a concrete call the impl's. A const parameter's clause is checked per call by consteval, as a constant refinement is [V]. N and B.SIZE are Int64 values in bodies and clauses, holding their clause as a fact.

## 4. Lowering

Constructor parameters are substituted before any instance is built: one instance per (function, Ctor), as per T today. Code grows with the instances a program reaches. MONO_DEPTH_LIMIT (64) and MONO_SIZE_LIMIT (65,536) bound it [V]; a Ctor takes no Ctor, so the set stays finite.

Const parameters: no merging is assumed. One walk over a body's core types classifies each const parameter:

- Layout-relevant: N is in the type of a local, parameter or result whose layout sets frame offsets, strides or copy sizes (`Array<T, N>`, `SmallArray<T, N>`, a record holding one). One copy per N.
- Value-only: N is read as a value or passed on. One body for every N, N a hidden Int64 argument.

Evidence for the second: SmallArray's push is one std/runtime body for every N, `saPush(hdr, stride, n, inl)` [V]. Specializing a value-only N (a constant loop bound) is licensed only by the benchmark table, fuel and code size on both engines. Bound lists equal after evaluation are one instance (`Array<T, 2 + 2>` is `Array<T, 4>`): identity, not merging.

The kernel sees only concrete instances. A generic std function has no stored row and is judged per program [V loader.rs], so every new impl is, as Array's map is today. A non-generic std body that calls a moved member writes a new callee name in its row; the given suite pins it.

SmallArray's bound. 1 to 64 (rules.rs SmallArrayCapacity, checker.rs at the SmallArray arm) has only the comment "bounded to keep the inline footprint small" [V]. The real constraint is the frame: FRAME_LIMIT is 8 KiB (trap.rs), enforced only by codegen's frame_fits [V]. The header is `len: Int64, cap: Int64, data: Int32, inline: T` [V std/arrays.vyrn]: 20 bytes, padding, then N strides of T. Deleting the 64 alone lets `vyrn check` accept a `SmallArray<Int64, 2000>` local the build refuses. So: layout gets one home outside vyrn-codegen (design-backends.md, prep track 4); then the frame limit, the sum of a body's locals, becomes a checker refusal (InlineTooLarge names the largest local); then the 1 to 64 rule goes. The declaration is `intrinsic type SmallArray<T, N: UInt32>`, and ArrayN's size is a UInt32 too, so non-negativity is the kind and no clause is needed. N = 0 is a valid degenerate case (an Array with an inline header), but saPush grows to `cap * 2` [V], which stays 0 from cap 0; the grow becomes `max(cap * 2, 1)`, one line.

## 5. Run-time values in types

A value parameter has a type as its kind; its argument is a name, never an expression.

```vyrn
type Index<xs: Array<T>> = Int64 where value >= 0 && value < xs.length     // T comes from xs
type Sized<T, n: Int64> = Array<T> where value.length == n

fn at<T>(xs: Array<T>, i: Index<xs>) -> T
fn find<T>(xs: Array<T>, x: T) -> Option<Index<xs>>
fn zipMap<T, U>(a: Array<T>, f: fn(T) -> U) -> Sized<U, a.length>
type Cursor = { xs: Array<Int64>, at: Index<xs> }
```

One home. A value type replaces the parameter clause (`i: Int64 where value < b.length`) and the `let` promise (core::check::Promise) [V decisions.md]: the inline `T where P` spelling stays, as an anonymous value type, but both are judged by one mechanism, the type's. `where` after a result type stays for clauses that relate several values (`value.length == old(xs.length)`, `P ==> Q`).

Where a name may appear. A value argument is a Place: a read parameter, an immutable binding, `self`, or, in a record declaration, a sibling field. A result type may name only read parameters, as a result clause may today [V language.md]. A cycle between sibling fields is refused. A value type over mutable module state is refused, because an `await` writes every global [V decisions.md].

Inference never makes a value type from an unnamed value. `let i = 0` is an Int64; `let i: Index<xs> = 0` proves the promise. A call substitutes argument names into the result type; an argument that is not a name (`find(load(), 3)`) decays the result to its base, `Option<Int64>`. That decay is the existential: what escapes is the base, or a record that carries the name with it.

Writes. A write to a name re-proves every live binding, field and element whose type names it, at the write, from the fact judgment's state after the write, as a promise is re-proved [V decisions.md line 51]. `xs.push(v)` keeps `Index<xs>` (the length grew); `xs.pop()` is refused while a live `i: Index<xs>` is not proven below the new length. Liveness matters: a binding no later code reads is not re-proved, so a program that drops its index after the pop is accepted. A re-proof the prover cannot settle is refused, never a run-time check: the check would sit on a value the write did not touch. `consume xs` decays every type naming xs to its base. A move `let ys = xs` renames: types naming xs now name ys.

Aliasing. Two live names never reach one array for writing: a modify argument is exclusive, and a copy is a new value whose facts come from Copy's clause `value == self` [V]. A call is the write for a modify argument: the caller re-proves from the callee's result clause. A field write `c.xs = ys` re-proves `c.at` there; `c.at = j` proves `j: Index<c.xs>`; reading `c.at` gives `Index<c.xs>`. An array of `Index<xs>` is re-proved through the element bounds the fact judgment already keeps (facts::Term::Ghost, elide::RecordFacts) [V].

Erasure. Every value type erases to its base before monomorphization, as Omit and Pick do [V decisions.md]. Layout, instances and wasm do not change. The only run-time checks are those today's rules already place: a construction `Index<xs>(i)` that is not proven, and a checkable comparison at a boundary of the value's own write. `Array<U, a.length>` is refused: Array<T, N> is an inline aggregate whose layout needs N at compile time, so a run-time length is written `Sized<U, a.length>`, which erases to `Array<U>`.

Size [G]: the carriers exist (fact_flow's names, promises, record facts), so the new code is the Place argument, substitution at calls, liveness-limited re-proof and decay, about 1,500 lines; the parameter-clause and promise paths it replaces are deleted in the same slices.

## 6. Refusals

One sentence per rule, in the style of rules.rs:

```
KindMismatch { name, i, want, got } "argument {i} of `{name}` is a {got}, and the parameter is a {want}"
ConstOutOfRange { arg, ty } "`{arg}` does not fit `{ty}`: arithmetic in a type does not wrap"
ConstDivZero { arg } "`{arg}` divides by zero in this instance"
ConstClause { arg, name, param } "`{arg}` breaks the clause of `{param}` in `{name}`"
ConstUnequal { want, got } "`{got}` is not `{want}`: their normal forms differ, and a type does not read facts"
ConstOnlyUnderArithmetic { tp, name } "cannot infer `{tp}` of `{name}`: it appears only under arithmetic; write it at the call"
ConstCompare {} "a comparison is not a type argument; a const argument is arithmetic over constants"
InlineTooLarge { name, bytes, max, ty } "`{name}` needs {bytes} bytes of stack, past the frame limit of {max}; its largest local is a `{ty}`"
DefaultNotTrailing { tp } "`{tp}` has no default, but an earlier parameter has one: defaults trail"
CtorUnbounded { tp } "`{tp}<_>` needs a constructor protocol bound: the bound's impl names the hole"
CtorNoHead { ty, tp } "cannot infer `{tp}`: `{ty}` is a record shape, not an application of a constructor; annotate it"
CtorArity { tp } "`{tp}` is a constructor parameter and takes exactly one type argument"
CtorBareImpl { protocol, ty } "`impl {protocol} for {ty}` names no hole: write `{ty}<_>`"
CtorImplHoles { protocol, ty } "`impl {protocol} for {ty}` needs exactly one `_`"
CtorMixedProtocol { protocol, name } "`{name}` in constructor protocol `{protocol}` must take `self: Self<..>` or no receiver"
ImplDemandsMore { head, protocol, member } "`{head}` demands more of its receiver than `{protocol}.{member}` does: an impl may read where the protocol consumes, never the reverse"
AssocConstMissing { protocol, ty, name } "`impl {protocol} for {ty}` does not bind `let {name}`"
ValueArgNotName { arg, ty } "`{arg}` is not a name, so `{ty}` cannot depend on it; bind it first"
ValueArgNotRead { name, ty } "`{ty}` in the result names `{name}`, which is not a `read` parameter"
ValueOverState { name, ty } "`{ty}` names module state `{name}`, which any `await` may write"
ValueFieldCycle { ty, a, b } "fields `{a}` and `{b}` of `{ty}` name each other"
ValueWriteBreaks { write, binding, ty } "`{write}` breaks `{binding}: {ty}`, which is read later; prove it or end `{binding}` first"
ValueArrayRuntime { arg } "`Array<T, {arg}>` is inline and needs a constant size; write `Sized<T, {arg}>`"
```

Deleted: SmallArrayCapacity, SmallArrayCapacityType, SmallArrayNeedsCapacity, ArraySize and TypeTakesNoInteger, replaced by TypeArity, KindMismatch, ConstClause and InlineTooLarge. SelfNotType narrows to an ordinary protocol. Each moved sentence is a refusal moved in the corpus diff, witnessed in tests/refusals.rs.

## 7. Tracks

Line targets are [G]. Each slice is one commit.

1. cg-args: Arg, Norm with literal and parameter atoms only, Head::Intrinsic for ArrayN and SmallArray; delete ConstInt, ArrayN, SmallArray. About -150 net. Licence: corpus diff byte-equal; VYRN_WASM_MANIFEST=check green (layout and spellings unchanged); lowering pin.
2. cg-params: TypeParam with Kind::Const(Int), clauses, impl<T, N: UInt32>; move SmallArray's and ArrayN's prelude rows (push, pop, swapRemove, replace, toArray: prelude.rs [V]) into std/arrays impls, the impl track's first consumer. N is a UInt32. Deletes the rows and SmallArrayCapacityType. SmallArrayCapacity (1 to 64) stays until slice 3. Licence: corpus diff with the moved sentences named; refusal witnesses under both binaries; given suite.
3. cg-size, after design-backends.md prep track 4 has given layout one home outside vyrn-codegen: InlineTooLarge for every local in the checker; only then delete the 1 to 64 rule; N = 0 and saPush's grow. Licence: corpus diff (the build's frame sentences become check sentences, each named); limits.rs; residue ratchet and shapesweep (a release path for N = 0); fuel pin.
4. cg-arith: Norm's arithmetic, min, max, defaults, expected-type inference for const parameters. Additive in Rust, std gains concat and append. Licence: corpus diff equal; witnesses for each new refusal.
5. cg-kinds: Bool and enum const kinds, module-let arguments, associated constants. Licence: corpus diff equal, witnesses.
6. cg-poly: the layout-relevant classification and the hidden argument. Licence: wasm manifest rows explained with wasm2wat, bench table on both engines, check-allocs, fuel.
7. vt-args: Kind::Value, Place arguments on refinement declarations (Index), read-parameter results, call substitution and decay, erasure. Licence: corpus diff equal; fnverdicts and whyproofs pins equal; witnesses.
8. vt-writes: liveness-limited re-proof at writes, consume decay, move renaming, dependent record fields; delete line 309's rejection. Licence: corpus diff; kernel corpus; given suite; witnesses for each write rule under both binaries.
9. vt-home: parameter clauses and let promises judged as value types; delete the Promise path and the parameter-clause carrier. Licence: corpus diff byte-equal (no refusal lost or gained), fnverdicts, whyproofs, canon.
10. kinds-head: Head for Array, Map, Stream, Task and the SIMD types; delete the six remaining variants; the unify, substitute and children arms collapse into App. The largest deletion: 426 variant uses [V counts]. Licence: corpus diff byte-equal, wasm manifest check green.
11. hkt-core: Bound, Ctor, Apply, Self<..> in protocols, member type parameters on MethodSig (it has none today [V]), static members, the capability weakening. Licence: corpus diff equal (no root uses it); kernel corpus and residue ratchet; witnesses.
12. hkt-std: prelude Mappable, Filterable, Foldable, Zip, Chain, Traverse; Array and Stream members move; impls for Option, Result, Map, SmallArray, Validation. BREAKING for `map(s, f)`. Licence: wasm manifest rows (instance names move) explained; given suite; docs/api regenerated; site tests.

## 8. The hard part

Deciding a value's constructor. Const generics are first-order and decidable once Norm is canonical by construction. HKT must recover a head from a type where records are structural with width subtyping [V decisions.md, Types] and sums resolve to Type::Enum. The toy, before any syntax: write head_of(ty) -> Option<(Head, Vec<Arg>)>, run it over the type of every binding and argument the checker records in the corpus, and count the ones without a head. If annotated generic records keep their App, section 3 holds; if they arrive resolved, the checker must keep the written type beside the resolved one, which is HKT's real cost.

The const toy: Norm alone, a property test that equal forms evaluate equal over random assignments, and the list of identities it refuses.

## 9. Open questions

1. `Array<U, a.length>` as the user wrote it: one spelling with two layouts (inline for a constant, heap for a name) would make a constant-size argument need a conversion where a name-size one does not. Recommended: refuse it and spell the heap form `Sized<U, a.length>` (section 5).
2. Mask<N> instead of Mask32x4 and Mask64x2? Recommended: keep the names as nullary intrinsics until a program is generic over lane count.
3. Supertraits (Chain implies Mappable)? Recommended: no; write `F<_>: Mappable + Chain`. The prelude's Num implies Ord is compiler-known (prelude::grants) [V] and stays the only case.
4. Should the capability weakening also cover ordinary protocols? Recommended: yes, one rule for every impl.
5. Folding a value-only N per instance by default? Recommended: no; share, and specialize only where a measured benchmark licenses it.
6. Nested lambdas: traverse's natural body nests one, which is refused [V decisions.md]. Recommended: keep the rule; each impl writes traverse as a loop.
