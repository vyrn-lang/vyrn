# Builtins into Vyrn, over a proved memory model

Track bv, design only. Read on N:/lang at main (dad0676c2), 2026-11-27. No
build or test ran, so no claim below is "tested". Each claim is marked
[verified] (read in code or docs), or [guess] (an estimate or a design claim
not yet checked against code). File and symbol pointers are relative to
`compiler/` unless they start with `std/` or `docs/`.

## 0. The answer in five sentences

1. The table holds 128 rows, not 84: 123 `b`/`ctor`/`mem`/`splat`/`op`/
   `view`/`unary` calls in `vyrn-frontend/src/prelude.rs` `table`, plus the
   five `ast::LOG_LEVELS` rows [verified, counted by grep]. The brief's 84 is
   stale.
2. 7 rows move with no new machinery, 50 become bodiless declarations that
   carry an effect, an audience and a generator route, 34 are single
   instructions that move out of the prelude as bodiless declarations, 32
   need the memory model, and 5 stay in the compiler. 7 + 50 + 34 + 32 + 5 =
   128 [verified count; the staging is design].
3. Raw memory needs no trusted module if every raw access is a typed
   operation on an owned container with a clause. The kernel's linear
   judgment then states ownership, aliasing and frees, as it does for any
   `Array<T>`, and the check prover states bounds and growth. A kept check is
   a run-time trap, never corruption. The `proved` key turns a kept check in
   the memory layer into a refusal, so the layer costs no check at run time
   [design; the `proved` key exists: `manifest::Proved`, docs/language.md
   "Proofs", verified].
4. The primitive is a capacity-bounded prefix vector: today's `Array<T>`
   triple `{ ptr, len, cap }`, minus growth. Slots `0..len` hold live values
   and `len..cap` hold none. Growth, `reserve`, `append`, `clear`,
   `copyFrom`, every map operation and the String builders become Vyrn over
   five array primitives and three String primitives (section 4.2).
5. The prover lacks four pieces for the toy, and the emitter lacks one for
   parity: a clause on a `modify` parameter with `old(..)`, strict order from
   `<=` and `!=`, a capacity term, core-level inlining of marked std
   functions, and identical-body merging in the module (section 4.6).

## 1. All 128 rows

Stage: 1 (expressible today), 2 (declaration with effect, audience, route),
I (one instruction: a bodiless declaration), 3 (needs the memory model),
K (stays in the compiler). "Fact" names what the kernel or prover reads from
the row today, and where it comes from after the move. Every row's `sig`
becomes the declaration's signature, and every capability with it, so the
kernel reads the same contract [verified: `kernel.rs` reads builtins only
through `prelude::capability`, `prelude::rebuilds` and the `write_back`
mark, `core.rs` 7227-7314].

| Rows | n | Stage | Becomes | Fact read today, and its source after |
|---|---|---|---|---|
| `@charCount`, `lineAt`, `colAt` | 3 | 1 | `std/text` `charCountV`, `lineAtV`, `colAtV` under their own names | none; `route` deleted. Bodies exist [verified `std/text.vyrn` 138-180] |
| `parse` | 1 | 1 | `std/runtime` `parseV`, renamed, moved to `std/text` | none; `route` deleted [verified `std/runtime.vyrn` 104] |
| `assert`, `assertEq` | 2 | 1 | `if !c { panic(..) }` in std, with the caller's site | `Spec::Asserts`, `Effect::Trap`: the trap effect then comes from the body's `panic` atom; the site needs a caller-site stamp (4.6, G9) |
| `@str` | 1 | 1 | `Show` impls for the scalars over `std/runtime` `intStr` | `Spec::Renders(Str)`, `fresh`: freshness follows from the signature (no `consume` heap parameter, no lend) [guess: `movecheck::call_may_forward` would need that rule for declared functions] |
| `args`, `readLine`, `readFile`, `readFileBytes`, `writeFile`, `writeFileBytes`, `writeStdout`, `renameFile`, `fsyncFile`, `listDir`, `listDirKinds` | 11 | 2 | the `std/runtime` `...V` bodies, exported under the builtin name | `effect` (an atom on the row) becomes a declared effect on the function; `route`/`gen_route` deleted |
| `print`, `logger`, `@trace`..`@error` | 7 | 2 | `std/log`, `std/io` functions over `writeAll`; the threshold a build constant | `Spec::Logs`, `Spec::Renders(Unit)`, `WriteOutput` atom: declared effect |
| `hostSocket`, `hostSleep`, `hostFetch`, `hostProcess`, `hostForeign`, `hostCancel`, `hostDone` | 7 | 2 | `extern` imports `vyrn_wait.*`, `export to` their std module | `Spec::HostWait`, `Spec::Effect`, `home`, `Waits`/`Net`/`Serve` atoms: declared on the import |
| `panic`, `@panicAt` | 2 | 2 | a `std` function over the `std/runtime/memory` `trap` import, result `Never` | `Spec::Traps`: the core's path end reads `Never`, not the row [guess: `core.rs` 6506 matches the row by `Spec::Traps`] |
| `toJson`, `fromJson`, `jsonSchema`, `schemaOf` | 4 | 2 | declarations whose body a generator writes per type | none; `loader::JSON_ENCODERS`, `JSON_DECODERS` already write the bodies [verified `loader.rs` 1535-1545] |
| `appPath`, `moduleInterface`, `moduleCode`, `contractOf`, `lex`, `vyrnModule`, `vyrnType`, `codeRuns`, `syntaxParser`, `syntaxReporter`, `render`, `name`, `diag`, `codeAt`, `at`, quote, `__vyrnGenReflect`, `__vyrnGenNextInt`, `__vyrnGenNextStr`, `__vyrnGenCode`, `__vyrnGenResult` | 21 | 2 | `extern vyrn_gen` imports and generator entries in `std/generator/code` | `Spec::Host`, `Spec::Routes(GEN_ENTRY_*)`, `GenOnly`: declared effect `genOnly`; the entry name is the declaration's route |
| `F32x4`, `I32x4`, `F64x2`, three `Splat`, ten vector ops, `@lane`, `@replaceLane`, `@anyTrue`, `@allTrue` | 20 | I | bodiless declarations in `std/simd` | `Spec::Lanes`: the signature; the lane index a compile-time operand as today |
| `@f32x4Load`, `@f32x4Store`, `@i32x4Load`, `@i32x4Store`, `@f64x2Load`, `@f64x2Store` | 6 | I | bodiless declarations with a clause | `Indexes::Lanes(k)` becomes `i: Int64 where value >= 0 && value + k <= xs.length`; a store's clause reads a `modify` receiver, so it waits for G1 |
| `float32Bits`, `float32FromBits`, `float64Bits`, `float64FromBits`, `@clz`, `@ctz`, `@popcount`, `@sqrt` | 8 | I | bodiless declarations in `std/bits`, `std/math` | `Spec::Bits`, `Spec::Unary`: the signature; `Unary`'s admitted widths need one declaration per width or a bound [guess] |
| `@push`, `@reserve`, `@clear`, `@append`, `@copyFrom` | 5 | 3 | Vyrn in `std/arrays` over the primitives | `Spec::Rebuilds`, `ShapeMap::Pushes/Same/Empties/Appends/CopiesFrom`: length from the result clause with `old(..)`; positions from the inlined body's primitive rows |
| `@at`, `atSet`, `@pop`, `@replace` | 4 | 3 | stay primitives of the prefix vector (P3) | `lends`, `Indexes::Element`, `ShapeMap::DropsLast/Writes`: kept on the primitive, the one home |
| `@swapRemove` | 1 | 3 | Vyrn: `swap(xs, i, last)` then `pop` | `ShapeMap::SwapsOut`, `Indexes::Element`: the primitives' facts, composed in the inlined body |
| `@toArray` | 1 | 3 | Vyrn over SmallArray's slots, or K until SmallArray moves | `Spec::Builds` |
| `@has`, `@remove`, `@keys`, `@tally`, `@tallyBytes` | 5 | 3 | `std/map` `Map<K, V>` in Vyrn over three arrays | `Spec::Finds/Removes/Builds/Rebuilds`: the declared signatures and result clauses |
| `@concat`, `@strAppend`, `bytes`, `stringFromBytes`, `stringOf` | 5 | 3 | Vyrn over the String primitives (S1-S3) and `std/text` `stringFault` | `fresh`, `Indexes::Bytes`, `ShapeMap::Extends/Same`, `home`: clauses on `from`, `to`; `export to "std/strpred"` |
| `close`, `fromArray`, `fromStep`, `boxStream`, `unboxStream`, `pullAt`, `@pull` | 7 | 3 | `std/stream` in Vyrn over `Box<T>` | `Spec::Builds/Effect/Pulls`, `home`: `Box<T>` makes the boxed address unnecessary, so the "read at any type" hazard of `boxStream` and `pullAt` goes [design] |
| `taskId`, `taskTake`, `taskFree`, `taskLeave` | 4 | 3 | `std/task` over `Box<TaskBlock<T>>` with an `Option<T>` result slot | `Spec::Tasks`, `home`, `fresh` |
| `blackBox` | 1 | K | an optimization barrier is the emitter's | `Spec::Barrier` |
| `@copy` | 1 | K | a derived walk per type, as a release is | `Spec::OwnType`, `ShapeMap::Same` |
| `orderBefore` | 1 | K | the core lowers it to key reads, and `fact_flow` reads the call | none in `Spec` [verified prelude.rs 984-996] |
| `hostResume`, `hostStop`, `taskWait` | 3 | K | suspension: the `$resumeRoot` dispatcher and a resume point | `Spec::Resumes`, `Spec::HostWait` |

Two tables beside the prelude fold into stage 2 [verified]: `effects::RUNTIME_ATOMS`
(4 rows, `vyrn-frontend/src/effects.rs` 163) and `trap::HOST_EXTERNS` (3 rows,
`trap.rs` 292).

What reads the rows today, by count of call sites outside `prelude.rs`
[verified, grep]: `ShapeMap::` 33 in `elide.rs`, 10 in `provenance.rs`;
`builtin(` 15 in `direct.rs`, 7 in `elide.rs`; `.fresh` 7 in `elide.rs`; `Spec::`
81 in `direct.rs`, 9 in `vyrn-lower`.

## 2. Stage 1: rows already expressible

The four routed rows (`@charCount`, `lineAt`, `colAt`, `parse`) already run
Vyrn bodies: `Builtin::route` names a `std` function, and `core::builtin_rows`
adds a `Spec::Routes` row for it [verified `core.rs` 393-405]. The row holds a
signature, a reserved name and the route. Moving them deletes the route field
for four rows and the `V` twins' renaming.

`assert` and `assertEq` are `if !c { panic(..) }`, with one missing piece:
the message names the caller's line. `@panicAt` gets its site from the loader
[verified prelude.rs 921-927]. G9 (4.6) gives a std function the same stamp.
`@str` becomes `Show` for the scalars over `intStr`, which is Vyrn already.
`print` needs the write effect, so it is stage 2.

How user code sees them. Three options:

- A. A prelude module. `std/prelude.vyrn` re-exports them; every module sees
  them unqualified; the names stay reserved, so a user `fn parse` is still
  refused as today (`prelude::tests::every_seeded_name_is_reserved_or_unspellable`).
  No program changes. The loader links the module only on a mention, as
  `RT_MODULES` does today (`loader.rs` 2210-2229) [verified mechanism].
- B. An explicit import: `import { parse } from "std/text"`. Every program that
  calls one changes; `vyrn fix` could add the import. Names stop being
  reserved. BREAKING.
- C. A prelude module whose names a local declaration shadows. No program
  changes, but a user `fn print` silently replaces the builtin: a change no
  diagnostic shows.

Recommendation: A. It deletes the most rows and changes no observable
behaviour; B can follow later as its own decision. C is rejected: a silent
shadow breaks "never break behaviour someone depends on".

## 3. Stage 2: declarations that carry an effect, an audience and a route

Today a row carries `effect`, `home`, `route` and `gen_route`. Each has a
language home already, or needs one small one:

- Audience: `home: Some("std/task")` is `export to "./task" fn`, which
  `std/runtime.vyrn` 541 already uses for `arenaSwap` [verified]. 15 rows carry
  `home` [verified count].
- Effect: an `extern` import gets its atom from `extern_effect`, which knows
  only `Extern` and the three `HOST_EXTERNS` [verified effects.rs 182]. The
  WASI imports in `std/runtime/memory` carry none, so `readFile`'s `FsRead` lives on the
  row, not on `fdRead` [verified]. One WASI import serves several effects
  (`fd_read` reads stdin and files), so the atom belongs on the std function
  that knows which, not on the import. Proposal: a declared effect on a std
  function's signature, admitted only in a module the loader lets import
  `std/runtime/memory`, joined with the body's atoms. A declared atom is a postulate, so
  it stays inside the one module that holds the imports [design].
- Generator route: `gen_route` picks another body under a generator host. A
  compile-time constant (`host.generator`) that the body branches on, which
  `Module::sweep` already prunes, replaces the field [guess: sweep removes the
  unreached branch's callee today, `std/runtime/memory.vyrn` 150-155 comment, verified].
- Generator entries: `Spec::Routes(GEN_ENTRY_*)` become `extern vyrn_gen`
  declarations whose name is the entry.
- Instructions (stage I): `std/runtime/memory` already declares bodiless functions the
  emitter maps to one instruction (`direct.rs` `mem_ins`, 2646) [verified].
  SIMD and bit views join that mechanism in their own modules.

Rows moved: 50 (stage 2) plus 34 (stage I). One extern piece is missing for
stage 3, G8: a host import that reads or writes guest memory (`fdRead`,
`fdWrite`, `pathOpen`) takes an address today. In the proved model it takes a
`read` or `modify` `Array<UInt8>`, which the emitter passes as pointer and
length, and the host's count of bytes written is checked against the capacity
before it becomes the length.

## 4. Stage 3: the memory model

### 4.1 What the model states

The model has five obligations. Each has one home.

| Obligation | Who states it | How |
|---|---|---|
| Bounds | check prover (`facts`, `elide`) | every primitive takes an index or a count with a clause; a kept clause is a run-time check |
| Initialisation | the primitive's contract | slots `0..length` are live, `length..capacity` hold nothing; no primitive reads past `length` |
| Aliasing | kernel (`Kernel::exclusive`, borrows) | a container is one owned value; `modify` arguments are exclusive by path; a borrow never escapes |
| Ownership of elements and frees | kernel (linear judgment) and the release walk | the container owns its live prefix; its release walk releases `0..length` and frees the block, as `Array<T>`'s does today |
| Growth | check prover and the kernel | growth is a new container, a move of the live prefix, and a store that releases the emptied old one |

No address appears in source above the primitives. So no proof needs a heap
model, a points-to relation or separation logic: the kernel's linearity is the
separation. The allocator is the exception (4.4).

The rejected alternative: a trusted unsafe module that the prover never
reads. `std/runtime/memory` with `std/runtime` alone in its audience is that design
today (docs/memory.md "The run-time layout", verified).

### 4.2 The smallest primitive set

Over `Array<T>`, whose layout stays `{ ptr, len: i64, cap: i64 }`
(docs/memory.md, verified). `xs.capacity` is new: a read of `cap`.

```
P1 withCapacity<T>(n: Int64 where value >= 0 && value <= LEN) -> Array<T>
     where value.length == 0 && value.capacity == n
P2 pushWithin<T>(xs: modify Array<T> where value.length < value.capacity,
                 v: consume T)
     where xs.length == old(xs.length) + 1 && xs.capacity == old(xs.capacity)
P3 at, atSet, pop, replace          (today's rows, kept as primitives)
P4 moveInto<T>(dst: modify Array<T>,
               src: modify Array<T> where dst.length + value.length <= dst.capacity)
     where dst.length == old(dst.length) + old(src.length) && src.length == 0
P5 swap<T>(xs: modify Array<T>, i: .. where 0 <= value < xs.length, j: ..)
P6 removeAt<T>(xs: modify Array<T>, i: .. where 0 <= value < xs.length) -> T
     where xs.length == old(xs.length) - 1      (one memory.copy; for Map)
P7 copyInto<T: heapless>(dst: modify Array<T>, src: Array<T> where ..)
                                               (one memory.copy; copyFrom)
```

Over `String`, whose layout stays one word with `len` and `cap` behind it:

```
S1 strWithCapacity(n) -> String  where value.byteLength == 0 && value.byteCapacity == n
S2 appendWithin(r: modify String where value.byteLength + s.byteLength <= value.byteCapacity, s: String)
S3 appendRange(r: modify String, s: String, from, to where 0 <= from <= to <= s.byteLength
               && r.byteLength + to - from <= r.byteCapacity) -> Bool
     false, and nothing appended, where `from` or `to` is a continuation byte
```

UTF-8 validity and the absence of NUL are kept by construction: S2 appends a
whole String, S3 cuts at character boundaries, and bytes enter a String only
through `stringFromBytes`, which validates. A literal's `byteCapacity` reads
as its `byteLength`, so S2 on a literal never has room and the grow path
copies it. `@strAppend` works this way: the store after it releases what the
place held, so the runtime may grow that buffer, and no ownership word exists.

Over a single value, for streams, tasks and the allocator:

```
B1 Box<T>: box(consume v) -> Box<T>, unbox(consume b) -> T, and read/modify projections
```

Seven array primitives, three String primitives and one box. Three of the
array ones (P3) exist. Each lowers to a few instructions the emitter writes
from a table, and the table is the trusted lowering (4.5).

What this does not cover: `SmallArray<T, n>`, which keeps an inline buffer
(decisions.md: "SmallArray stays built in because it needs an uninitialized
place", verified). The same prefix-vector contract with inline storage,
`InlineVec<T, n>`, would cover it; that is slice S15 and open question Q6.

### 4.3 The toy: `Array<Int64>` push and index, proved

`std/arrays.vyrn`, a module in the `proved` key, so any check kept here is a
refusal:

```vyrn
/// Pushes `v`, doubling the capacity when the array is full.
export inline fn push<T>(xs: modify Array<T>, v: consume T) -> Unit where xs.length == old(xs.length) + 1 {
    if xs.length == xs.capacity {
        if xs.capacity > 1073741823 {
            panic("out of memory")
        }
        let c = if xs.capacity == 0 { 4 } else { xs.capacity * 2 }
        let mut g: Array<T> = withCapacity(c)
        moveInto(g, xs)
        xs = g
    }
    pushWithin(xs, v)
}
```

Write `n = old(xs.length)`, `k = old(xs.capacity)`. The axiom of every array
is `0 <= length <= capacity <= LEN`, `LEN = 2^31` (`facts::LEN_MAX`,
`trap::LENGTH_LIMIT + 1`, verified).

Path A, `n != k`:
- `pushWithin` needs `n < k`. Premises: `k - n >= 0` (axiom) and `k - n != 0`
  (the `if`'s false side). This is G2: strict order from `<=` and `!=`. Today
  a disequality proves only a divisor (decisions.md, verified).
- Result: `xs.length == n + 1` from P2's clause.

Path B, `n == k`, `k <= 1073741823`:
- `c`: in the `then` arm `k == 0` and `c = 4`; in the `else` arm `k != 0`, so
  `k >= 1` (G2 again, from `k >= 0`), and `c = 2k`. `2k` is exact because
  `k <= 2^30 - 1` (`elide::Walk::fits`, verified to exist). The join keeps
  `c >= k + 1`: `4 >= 0 + 1`, and `2k >= k + 1` from `k >= 1`. That is a fact
  over a joined definition; `facts::Prover::least` keeps bounds across a join
  that defines a term (decisions.md, verified), so the join keeps
  `c - k - 1 >= 0` [guess: whether `least` keeps a relation to `k`, not only
  constant bounds, is unchecked].
- `withCapacity(c)` needs `0 <= c <= LEN`: `c <= 2^31 - 2`. One premise.
- `moveInto(g, xs)` needs `0 + n <= c`: `n == k`, `c >= k + 1`. Two premises.
- After it: `g.length == n`, `xs.length == 0`, `g.capacity == c`.
- `xs = g` releases the old `xs`, whose length is 0, so its release walk frees
  only the block. The kernel places that release as for any store
  (docs/memory.md "The compiler places every release", verified).
- `pushWithin(xs, v)` needs `n < c`: `c >= k + 1 = n + 1`. One premise.
- Result: `xs.length == n + 1`.

Both paths prove the result clause, so the join proves it. Every check in the
body is proved, and `push` is trap-free except for `out of memory`, which
`verdict::trap_free` already leaves out (decisions.md, verified).

Index: `xs[i]` stays `@at` with its check `0 <= i && i < xs.length`, judged
as today. A caller's loop proves it from `Term::Len`. Nothing moves.

A caller:

```vyrn
fn squares(n: Int64 where value >= 0 && value <= 1000) -> Array<Int64> where value.length == n {
    let mut out: Array<Int64> = []
    let mut i = 0
    while i < n {
        out.push(i * i)
        i = i + 1
    }
    return out
}
```

Today the `@push` row's `ShapeMap::Pushes(1)` states `+1` (elide.rs 6169,
verified). After, the result clause of `push` states it, read by
`elide::Walk::ensured`, which already reads a direct callee's result clause
(decisions.md, verified); G1 extends it to `old(..)` of a `modify` argument.

What the toy shows the prover lacks: G1, G2, G3 (the `capacity` term). What
it does not exercise: position maps and sortedness (4.5, G4) and the
allocator (4.4).

### 4.4 Array, Map and String over the primitives

- `Array<T>` growth (`push`, `reserve`, `append`, `clear`, `copyFrom`): about
  60 lines of Vyrn in `std/arrays` [guess], replacing `arrPush`,
  `arrReserve`, `arrAppend`, `arrCopyFrom`, `arrClear` (`std/runtime.vyrn`
  885-1015, 130 lines, verified) and `direct.rs` `arr_rebuild` 118,
  `push_elem` 39, `arr_elems` 26, `arr_elems_if` 24, `arr_recv` 26,
  `swap_remove_at` 44 (about 280 lines by function span, verified spans; the
  attribution of each span is a guess). The growth policy stays exactly:
  0 to 4, then doubling; `reserve` grows to exactly `len + n`; `append` to the
  larger of `2 cap` and the need (runtime.vyrn comments, verified), so
  allocations do not move.
- `Map<K, V>`: a record in `std/map`,
  `{ keys: Array<K>, vals: Array<V>, idx: Array<Int32> } where keys.length == vals.length`.
  The rule makes one length term of both columns (`facts::Term::Col`,
  verified). An index entry is a position plus one, 0 empty, so the record
  element fact "every element at least zero and below a field's length by
  one" bounds a column read through the index (`elide::RecordFacts`,
  verified to exist for integer array fields). Hashing is a `Hashable`
  protocol method (prelude protocols, verified). `remove` uses P6. This
  replaces `mapFind`, `mapPut`, `mapReindex`, `mapReserve`, `mapRemoveAt`,
  `mapKeysCopy` (runtime.vyrn 672-885, about 210 lines) and `direct.rs`
  `map_set` 122, `map_tally_bytes` 115, `map_tally` 78, `map_remove` 83,
  `map_at` 65, `map_keys` 43, and seven smaller ones (about 670 lines by
  span) [verified spans]. The header grows from five words to three
  24-byte triples [guess: 40 to 72 bytes].
- `String`: `@concat` is `strWithCapacity(a + b)` and two S2; `@strAppend`
  is S2 or a grow; `stringOf` is S3; `bytes` is a loop of `pushWithin` or one
  P7 over the bytes. Replaces `strNew`, `strConcat`, `strAppend`, `strOf`,
  `bytesOf` (runtime.vyrn 560-1075) and `direct.rs` `str_range`,
  `str_from_bytes`, `str_value`, `str_dup`, `str_append_shadow` and kin
  (about 270 lines by span).
- Streams and tasks: `Box<T>` holds a stream where `boxStream` returns an
  address today, and a task's block. A task's result slot is `Option<T>`,
  `None` until the root stores it; `taskTake` matches it and traps on
  `None`. That costs one tag word and one branch, and needs no proof across
  the run queue, which no linear fact states [design].

### 4.5 How a body's summary replaces each Spec fact

| Spec fact today | Read by [verified] | After |
|---|---|---|
| `ShapeMap` length arms (`Pushes`, `DropsLast`, `Empties`, `Appends`, `CopiesFrom`) | `elide.rs` 6167-6180, `Moves::of` 946 | a result clause with `old(..)` on the Vyrn function (G1), read by `Walk::ensured`; `Moves` becomes the clause's exact delta |
| `ShapeMap` position classes | `provenance.rs` 1154-1190 | kept on P2, P4, P5, P6, P3 only; a Vyrn container function is inlined into the caller's core (G4), so provenance composes primitive rows |
| `@push` obligation, `@pop` switch, `@copy` | `fact_flow` (compiler.md "fact judgment", verified) | the same, over inlined primitive rows; `@copy` stays K |
| element templates through `push`/`append`/`copyFrom`/`clear` | `elide` (decisions.md, verified) | the same rules on the primitives, through inlining |
| `Indexes::Element`, `Bytes`, `Lanes` | `check.rs` | a parameter clause on the primitive or the intrinsic; the check row is the clause check |
| `fresh` | `movecheck::call_may_forward`, `elide`, `facts` | derived: no `consume` heap parameter and no lend means a fresh result [guess: needs a rule in `call_may_forward` for declared functions] |
| `Spec::Rebuilds` and `write_back` | `kernel.rs`, `core.rs` 7227 | gone for growth: `push` takes `modify xs`, an ordinary `modify` argument; `rebuilds` stays only while a primitive returns its receiver |
| `Spec::Removes` | `direct.rs`, `typed.rs`, `lib.rs` | P3 `pop`, `replace` keep it; `@remove` and `@swapRemove` become `modify` functions |
| `effect`, `home`, `route`, `gen_route` | `effects.rs`, `loader.rs`, `stdrows.rs` | stage 2 declarations |

Why inline, not a summary per function: a position map is a statement about
every position ("each position reads itself, then `v`"), which no linear fact
over terms states. `provenance` and `fact_flow` already compose builtin rows
inside a body. Inlining a marked, non-recursive std function into the core
before those walks keeps them unchanged and moves the facts onto seven
primitives instead of 32 rows. A summary per function would be a second walk
for each of them [design].

The verdict of an inlined body: the function is judged once as written, in
its own module, under its own clauses. A copy inlined at a call site keeps
that verdict, because the call site checks the clauses the body assumed (a
clause check is a row like any other: elide.rs module doc, verified). So the
`proved` refusal is the std module's, never the caller's.

### 4.6 What the existing prover and emitter lack

Sizes are guesses from the files the piece touches.

| Gap | What | Touches | Size [guess] |
|---|---|---|---|
| G1 | A clause on a `modify` parameter, read at entry, and `old(x.length)`, `old(x.f)` in a result clause, read at exit. Today both are refused: `ClauseChanges`, `ResultClauseChanges` (`rules.rs` 692, 780, verified) | `validate`, `core::check::Ensures`, `elide::Walk::ensured`, `elide::frames` | 300-500 lines; deletes the `ShapeMap` length arms (about 60 lines) |
| G2 | Strict order from `a <= b` and `a != b`, with a certificate kind `Cert::verify` checks | `facts.rs` | 50-100 lines |
| G3 | `Term::Cap(Name)` and its axiom `Len <= Cap <= LEN`, and `byteCapacity` for a String | `facts.rs`, `elide.rs` | 80-150 lines |
| G4 | Core-level inlining of `inline` std functions, after `core::build`, before `augment` | `core.rs`, `lower` worklist | 400-700 lines |
| G5 | `sizeOf<T>()` as a literal in an instance's core, for P1's byte count | `core.rs`, `elide` | 30-60 lines |
| G6 | `exchange(place, v) -> T` for a place of module state, which no function may take today (docs/memory.md "Module state is never taken", verified) | `kernel.rs`, `core.rs` | 60-120 lines; S14 only |
| G7 | Identical function bodies merged in the module: `push<Int64>` and `push<UInt64>` emit the same code | `wasm.rs` `Module` | 100-200 lines |
| G8 | Extern buffer parameters (section 3) | `direct.rs`, `checker` | 150-250 lines |
| G9 | A caller-site stamp for a std function, as `@panicAt` has | `loader.rs` | 50-100 lines |

Nothing in the list needs a product of two values, a quantifier or a heap
model. The search depth holds: the toy's longest goal uses two premises,
inside the limit of three for a check's goal (`facts::Prover::ge0_deep`,
decisions.md, verified).

### 4.7 The allocator

`malloc` and `free` are Vyrn today over raw loads and stores of the heap
(runtime.vyrn 228-305, verified). Proving them over addresses needs a heap
model. Two ways out:

- (a) Keep them as the one postulate: `alloc(n)` answers a block disjoint
  from every live block; `free` takes one. Their own accesses are unproved.
  The free audit and `shapesweep` test the claim, as they do today.
- (b) Write them over typed blocks. `memoryGrow(pages) -> Option<Block>`,
  `split(consume b, n) -> (Block, Block)`, and a free list of
  `Box<FreeNode>` whose node lives in its own block. Disjointness is the
  kernel's linearity: a block has one owner. The class heads are module
  state, so a pop needs G6. The remainder of the bump tail at a grow goes to
  a class's list, so no join primitive and no address fact is needed
  [design].

The user's rule forbids a trusted module, so (b) is the target, as the last
slice (S14). Until it lands, (a) holds, named in the commit bodies as the
remaining postulate. Q3 asks for the user's decision.

### 4.8 What the trusted core becomes

Trusted after S14 [design]:
- the kernel's three judgments (`kernel.rs`, `typed.rs`, `effects.rs`) and
  `facts::Cert::verify`;
- the elision postulate: by exclusivity no other name writes a live name's
  source (elide.rs module doc, verified);
- the lowering of P1-P7, S1-S3, B1, the block primitives, the instructions
  and the host imports: one table in `direct.rs`, a few instructions each;
- the length postulate `length <= LENGTH_LIMIT + 1`, which P1 and S1 then
  check at their one call site instead of `malloc` (`trap.rs` 55-65,
  verified).

Leaves the trusted core: `std/runtime/memory`'s address loads and stores, `addr`,
`adopt` (18 uses, all in `std/runtime`, verified), the untyped bodies of
`std/runtime` (1,922 lines, 289 lines that load or store, verified), and
the container and String emission in `direct.rs` (about 1,600 lines by span
[guess]).

## 5. Cost

| Layer | What can regress | Stage | Licence |
|---|---|---|---|
| Allocations | a growth policy that differs by one step | 3 | `check-allocs.sh` against main, 0.1 percent; `compiler_scaling` |
| Fuel | a call per container operation where the emitter inlines code today: the map paths stay in `direct.rs` because one call level cost 14 percent on k-nucleotide under wasmtime (compiler.md, verified) | 3 | `fuel` pin, 0.1 percent, or `Fuel-Budget:` with its gain; the bench table on k-nucleotide, both engines, interleaved, best of N |
| Fuel | a clause check kept at a call site of a primitive | 3 | none should exist inside `proved` modules; a user call site keeps `xs[i]`'s check as today |
| Compile speed | more std bodies judged, a larger core after G4 | 3 | `check-speed.sh` main against head, both without incremental |
| Wasm size | one instance of `push<T>` per element type, where one `arrPush(stride)` serves all today | 3 | `wasmhash` manifest rows explained; G7 merges equal bodies |
| Verdicts | a kept check in a std body changes `trap-free` and kernel verdicts of every caller | 3 | `fnverdicts` pin; `proved` makes such a check a refusal first |
| Ownership | a primitive's contract that differs from today's row | 3 | kernel corpus, residue ratchet on both engines, `shapesweep` (both families) |
| Diagnostics | a refusal that named a builtin now names a std function, or moves line | 1, 2 | refusal corpus, diagnostics pin, `syntaxgate`, playground tests |
| Effects | a declared atom that differs from the row's | 2 | `effects` census, `given` suite, corpus diff |

What the emitter needs to stay at parity [design]: G4 inlines `push`'s body,
so the fast path is the length test and P2's store, as today's `arrPush`
call plus element store, minus one call. The map paths need G4 for
`map_set`, `map_at` and `map_tally`, or k-nucleotide regresses by the
measured 14 percent. G7 bounds the size cost. No engine inlining is assumed
(decisions.md: "wasmtime does not inline unless asked", verified).

## 6. Slices

One PR each, in order. Each lists its licence beyond the short gate list.

1. S1 `refactor(frontend)`: `@charCount`, `lineAt`, `colAt`, `parse` become
   `std/text` exports behind the prelude module (Q1). Deletes 4 rows and
   their routes. Licence: corpus diff equal; diagnostics pin; manifest
   check (the called function is the same body).
2. S2 `feat(frontend)`: G9, then `assert`, `assertEq`, `@str` in std.
   Deletes 3 rows, `Spec::Asserts`, `Spec::Renders(Str)`. Licence: corpus
   diff, refusal corpus, fuel.
3. S3 `refactor`: declared effects and `export to` for the 11 I/O rows,
   `print`, `logger` and the levels, the host waits; fold
   `RUNTIME_ATOMS` and `HOST_EXTERNS`. Deletes 23 rows and the `effect`,
   `home`, `gen_route` fields for them. Licence: effects census, `given`,
   floor tests, corpus diff.
4. S4 `refactor`: generator imports and entries (21 rows) and the four
   reflection rows as declarations. Licence: generator fixtures, `given`,
   generator cache tests.
5. S5 `refactor(codegen)`: the 34 instructions as bodiless declarations in
   `std/simd`, `std/bits`; the six lane loads and stores keep
   `Indexes::Lanes` until S7. Licence: manifest check, `wasmhash`.
6. S6 `feat(lower)`: G2 and G3. No row moves. Licence: witnesses that prove
   a new check, check oracle (`check-elision.sh`), `fnverdicts`, `canon`.
7. S7 `feat`: G1. Refusals `ClauseChanges` and `ResultClauseChanges` change
   meaning: observable, `BREAKING CHANGE:` for a program that relied on the
   refusal. Licence: refusal corpus with each lost and gained witness,
   `given`, `whyproofs`.
8. S8 `feat(lower)`: G4, core inlining, with no std function marked yet,
   then one (`std/arrays` `map`). Licence: lowering pin, `verdicts`,
   compile speed.
9. S9 `refactor(std)`: P1, P2, P4 and `capacity`; `push`, `reserve`,
   `append`, `clear`, `copyFrom` in Vyrn; `std/arrays` in `proved`; G5 and
   G7. Deletes 5 rows' Spec, their `ShapeMap` arms and about 400 lines of
   runtime and emitter [guess]. Licence: residue ratchet both engines,
   `shapesweep`, allocs, fuel, bench table, `check-speed`.
10. S10 `refactor(std)`: P5 and `swapRemove`. Licence as S9.
11. S11 `refactor(std)`: S1-S3 String primitives; `@concat`, `@strAppend`,
    `bytes`, `stringFromBytes`, `stringOf`. Licence as S9, plus `site`
    tests.
12. S12 `refactor(std)`: `Map<K, V>` in Vyrn with P6, P7. Licence as S9,
    and the k-nucleotide and site export benches; this is the slice most
    likely to need a budget line.
13. S13 `refactor(std)`: `Box<T>`; streams (7 rows) and tasks (4 rows).
    Licence as S9, plus the task and serve fixtures.
14. S14 `refactor(std)`: G6 and G8; the allocator and the WASI I/O over
    typed blocks and buffers; `std/runtime/memory` keeps only `memoryGrow`, the
    imports and `trap`; `addr` and `adopt` deleted. Licence as S9, and
    allocs must stay equal to the byte, because the classes do not change.
15. S15 (optional) `InlineVec<T, n>` and `SmallArray` in Vyrn (Q6).

After S14 the prelude holds 5 compiler rows (stage K) plus whatever stage I
leaves (Q2). Every docs change goes in the slice that makes it: S9 amends
decisions.md "No raw-memory view or `unsafe`. `Array` is the primitive":
`Array` stays the primitive, its growth is Vyrn. S14 amends docs/memory.md
"Only `std/runtime` may import `std/runtime/memory`".

## 7. Open questions, each with a recommendation

- Q1. How do moved rows reach user code: a prelude module, an explicit
  import, or a shadowable prelude? Recommend the prelude module with the
  names still reserved (section 2).
- Q2. Is a single wasm instruction (SIMD, bit views, `clz`, `sqrt`) a
  primitive like `+`, declared without a body? Recommend yes; writing `clz`
  as a loop loses speed for no safety gain.
- Q3. The allocator: proved over typed blocks (4.7 b), or the one stated
  postulate (4.7 a)? Recommend (b) as the last slice, with (a) named as
  the remaining postulate until it lands.
- Q4. Core inlining (G4) or a summary per function for position maps,
  sortedness and element templates? Recommend inlining: it reuses the walks
  and moves the facts onto seven primitives.
- Q5. `Map<K, V>` as a Vyrn record over three arrays (header about 40 to 72
  bytes), or a column primitive with one shared length? Recommend the
  record, measured in S12; a column primitive only if footprint or fuel
  regresses past the gate.
- Q6. `SmallArray`: keep it built in (the decision stands), or
  `InlineVec<T, n>`? Recommend keeping it until S14 is merged.
- Q7. A task's result slot: `Option<T>` with a run-time match (one word,
  one branch), or a typestate proof across the run queue? Recommend
  `Option<T>`; no linear fact states a run queue's order.
- Q8. G1 adds `old(..)` to clauses: should it be surface syntax users
  write, or only std? Recommend surface syntax: it is the same clause
  grammar, and `insertSorted`-style helpers in user code need it.
- Q9. A generator host's route: a compile-time `host.generator` constant
  in the body, or a declaration attribute? Recommend the constant: no new
  grammar, and the sweep already prunes the dead branch.

## Decisions (user, 2026-11-27)

- Q3: the allocator is proved last (S14); until then it is the one stated postulate, named in each commit body.
- Q5: Map is a Vyrn record over arrays, held to parity in S12 or the slice stops.
- Q2, Q4, Q6, Q7, Q8, Q9: as recommended.
- Batching: slices run as few tracks as possible, one commit per slice, gates once per track.
- Q1: open. The user asks that these functions attach to types, and the types come in by default. Proposal under discussion: a type brings its home module's functions (T.f(..) and x.f()), the prelude types live in a default-imported std module. This amends decisions.md "No inherent methods".
