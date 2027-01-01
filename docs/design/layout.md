# Track layout, phase 1: runtime layout from declarations

Checked against main at cbe254f on 2026-12-17. The work this design leaves open is in `docs/backlog.md`, section "Runtime layout from declarations", with the file or command that shows each item open. The text below is the design as written; its counts and line numbers are those of its own date.

State: N:/wt-h1 at origin/main 089806c6c. No code changed. Counts come from
two read-only scripts kept beside this note:
C:/t/layout/tmp/scan/census.py (the layout census, run from the worktree root,
`-v` prints per function) and C:/t/layout/tmp/scan/reach.py (which pinned roots
reach each operation). Raw output: C:/t/layout/tmp/census.txt and
C:/t/layout/tmp/reach.txt.

Problem in one sentence: the bytes of String, Array, SmallArray and Map are
stated by hand in two languages, 223 times in Rust and 97 times in
std/runtime, and no declaration says what they are.

## 1. The layout census: baseline 320

Counting rule. A statement is a literal that encodes a layout fact (an offset,
a field index, a header size, a tag position, a block size), or the definition
of a named constant or helper that holds one. A call of a named helper or a use
of a named constant is a read of that home, not a statement, so `str_len(b)` at
13 sites counts once, at its definition. The scripts are regexes; I read every
hit in the families below except R2, which I spot-checked by function.

Rust (vyrn-codegen, vyrn-genwasm, vyrn-lower; one frontend row):

| Family | File | Functions | Count |
|---|---|---|---|
| R1 shape arms | codegen/lib.rs | shape_of: Str/Logger/Task, Array, Stream, Map, ArrayN, SmallArray, Record, Enum, Code handle, Fn | 10 |
| R1 layout rules | codegen/lib.rs | in_layout_order, variant_slots_of, enum_slots_of | 3 |
| R1 sum payload rule | frontend/types.rs | payload_words, payload_boxed | 2 |
| R1 hand-built shapes | codegen/direct.rs | repr 2, task_block, task_result_at, cap_block | 5 |
| R2 literal field index `fields[k]` | codegen/direct.rs | 38 functions; largest copy_body 18, stream_next 13, map_tally_bytes 12, stream_release_at 10, rel_body 8 | 155 |
| R3 type-keyed header index | codegen/direct.rs | pop_at 2, swap_remove_at 2 (`Type::Array(_) => 1`, `Type::SmallArray(..) => 0`) | 4 |
| R4 String header | codegen/direct.rs | SHDR, literal (len then cap, cap all ones), cap_at (`word_at(4)`) | 3 |
| R4 String ends in NUL | genwasm/lib.rs | cstr | 1 |
| R5 word 0 of a block (sum tag, payload word, box magic) | codegen/direct.rs | map_tally 4, map_tally_bytes 3, build_variant 2, 10 others 1 each | 20 |
| R6 literal block bytes (`I32Const(8)`, `copy(16)`, bucket 16, key 4) | codegen/direct.rs | 12 functions, 1 each | 12 |
| R7 runtime heap map copied into Rust | direct.rs ARENA_ON (476), wasm.rs HEAP_HEADER_BYTES (8768) | 2 |
| R8 map key column (kind, stride) | codegen/direct.rs | MapKey::kind 3, MapKey::stride 3 | 6 |
| Rust total | | | 223 |

vyrn-lower states no offset: its "header" (core.rs hoist_headers,
kernel.rs element stores) is a path, not bytes. Its one `fields[0]` hit
(elide.rs) is a term, not a layout.

std/runtime.vyrn (allocator, audit and I/O scratch layouts excluded; they are
the runtime's own, not a built-in type's):

| Type | Functions | Count |
|---|---|---|
| Array `{data@0, len@8, cap@16}` | arrPush 6, arrReserve 6, arrAppend 8, arrCopyFrom 7, arrClear 2, bytesOf 4, argsAt 3, bytesBox 3, writeFileBytesV 2, writeStdoutV 2, splitNames 3 | 46 |
| String header `{len@-8, cap@-4}`, block = cap + 9 | strNew 4, strConcat 2, strAppend 6, strOf 1, printStr 1, readLineV 3, err3 1, readFileFrom 2, readFileAt 2 | 22 |
| Map `{keys@0, vals@4, len@8, cap@16, idx@24}` | mapReserve 9, mapRemoveAt 7, mapKeysCopy 2 | 18 |
| SmallArray `{len@0, cap@8, data@16, inline@24}` | saPush 6 | 6 |
| map key column | mapKeyStride | 3 |
| heap map (476, 8768) | strNew, malloc | 2 |
| std/runtime total | | 97 |

Baseline: 320 (Rust 223, std/runtime 97). Outside the brief's crates and not
counted: vyrn-cli/src/wasmrun.rs reads the audit table (`table + 16 + 32 * k`,
4 offsets) that direct.rs compile_inner also states (`I32Const(32)`, in R6);
docs/memory.md "The run-time layout" restates String, Array and Map in prose.

What the 320 say. Option, Result, user enums and records are not per-type
facts in Rust: they follow two rules, the sum rule (an i64 tag word, then one
i64 slot per payload word of the widest variant, a payload boxed unless
payload_boxed says inline) and the record rule (descending alignment, then
name). Option and Result already are std declarations (std/option,
std/result) read through the sum rule. Those rules are the engine; they stay.
The per-type facts are the four headers: String, Array, SmallArray, Map. Of the
320, 155 + 4 + 4 arms + 3 + 6 = 172 in Rust and 95 in std/runtime are header
facts that a declaration can replace. Stream (6 words), the fn value
`{tag, payload}` and the task block are built-in layouts outside the brief's
list; R2 and R5 include their sites (stream_* 33 of R2).

## 2. Emitter arms that implement a std operation

Lines are the Rust function's span in direct.rs. Reach is the number of the
249 roots of tests/pins/wasm-sha256.tsv, and of the 11 programs of
tests/pins/fuel.tsv, whose source closure (the root plus every module it
imports, transitively) names the operation. It is an upper bound: the sweep
drops a std function no run reaches. Phase 2 replaces it with the exact moved
rows from `VYRN_WASM_MANIFEST=write`.

| Operation | Emitter arm (lines) | Runtime call today | Manifest rows | Fuel rows |
|---|---|---|---|---|
| push (Array) | arr_rebuild 114 shared, push_elem 38 | arrPush on every push | 132 | 10: fannkuch fasta jsondecode knucleotide mandelbrot nbody pidigits regexredux revcomp spectralnorm |
| push (SmallArray) | arr_rebuild arm, sa_parts 26 | saPush | 6 | 0 |
| pop | pop_at 58 | none | 12 | 2: knucleotide regexredux |
| swapRemove | swap_remove_at 40 | none | 43 | 1: regexredux |
| replace | replace_at 36 | none | 18 | 1: regexredux |
| reserve | arr_rebuild | arrReserve | 27 | 3: knucleotide regexredux revcomp |
| clear | arr_rebuild, arr_elems 23 | arrClear | 3 | 2: fasta revcomp |
| append | arr_rebuild | arrAppend | 23 | 2: regexredux revcomp |
| copyFrom | arr_rebuild, arr_elems_if 20 | arrCopyFrom | 3 | 1: fannkuch |
| copy (deep) | copy_body 191, str_dup 22 | malloc | 95 | 2: knucleotide regexredux |
| toArray (SmallArray) | sa_to_array 43 | none | 1 | 0 |
| array literal on the heap | array_lit_heap 39, heapify 31 | malloc | (most) | not counted |
| Map store and read `m[k]` | map_set 119, map_at 63, map_find 14, map_scan 17, map_put 14, map_reserve 19, map_key_local 36, map_val_addr 8 | mapFind, mapPut, mapReserve | 37 | 3: jsondecode knucleotide regexredux |
| has | Finds arm, map_find | mapFind | 3 | 0 |
| remove (Map) | map_remove 58 | mapRemoveAt | 12 | 0 |
| keys | map_keys 40 | mapKeysCopy | 27 | 3: jsondecode knucleotide regexredux |
| tally, tallyBytes | map_tally 74, map_tally_bytes 110 | mapFind, mapPut | 5 | 1: knucleotide |
| String + and interpolation | str_join 54, str_bin 12 | strConcat | 103 (lower bound) | 3: fasta knucleotide regexredux |
| String accumulator | append_in_place 77 | strAppend | with + | with + |
| bytes | bytes_of 20 | bytesOf | 68 | 5: fasta knucleotide mandelbrot regexredux revcomp |
| stringOf | string_of 22 | strOf | 39 | 2: knucleotide regexredux |
| stringFromBytes | string_from_bytes 25, str_from_bytes 34 | strFromBytes | 61 | 3: fasta knucleotide regexredux |
| String slice | str_range 54 | strNew | not counted | not counted |
| =~ | str_match 29 | regexRun | 12 | 1: regexredux |
| Stream ops | stream_from_array 30, stream_from_step 59, stream_next 151, stream_release_at 78, stream_box 26, stream_unbox 24, stream_pull_at 41 | malloc | 12 | 0 |
| release walk of a container | rel_body 153, rel_word 29, rel_for 25 | free | (all) | (all) |

Index, length and for (walk 68, length_of 37, elem_addr 10, load_elem 17) are
the intrinsic members std/types/builtins declares. They are one or two loads; they
stay intrinsic and only change to read named header fields.

Which ones the licence lets move. The brief's licence is "fuel and manifest
equal for built-ins". Every row above has manifest rows, and an operation that
becomes a call of a Vyrn body writes other bytes in every root that uses it, so
under that licence no operation moves; only a slice that writes the same bytes
does (sections 3 S1 and S2). The operations with no fuel row are has, remove,
SmallArray push, toArray and Stream: they can move under "manifest rewritten
and every moved row explained, fuel equal" (AGENTS.md's lowering licence),
because no fuel program reaches them. push, the Map paths, + and bytes reach
most fuel programs; they need a measured answer to the hard part first.

Verified on two roots (`VYRN_WASM_NAMES=1 vyrn emit-wat`, main's binary):
nbody calls runtime$arrPush 7 times and knucleotide 11 times, and
knucleotide's map paths call mapFind 3, mapPut 2, mapSlotI64 2 and
mapSlotBytes 2 times. So push already pays one call per push today: the
growth test is inside arrPush, and only the element store is inline.

## 3. Design

### Data model

The home of a built-in type's layout is its declaration in its home module.
An intrinsic type takes an ordered field list:

```
// std/arrays
export intrinsic type Array<T> { data: Int32, len: Int64, cap: Int64 }
// std/map
export intrinsic type Map<K, V> { keys: Int32, vals: Int32, len: Int64, cap: Int64, idx: Int32 }
// std/arrays (SmallArray<T, N> has the home of Array<T>)
export intrinsic type SmallArray<T, N> { len: Int64, cap: Int64, data: Int32, inline: Array<T, N> }
// std/strings: the value is the address just past these fields
export intrinsic type String { len: UInt32, cap: UInt32 }
```

Invariants:
- The fields lie in declared order, each at its natural alignment, padded as
  shape's Struct pads. This is not the record rule, and must not be: a record
  sorts by alignment then name, which would put Array's `data` last and move
  every array offset. An intrinsic type is not a record, so the record
  interchangeability rule does not reach it.
- Only std/runtime and the type's home module name the fields; the loader's
  existing std/runtime/memory fence is the audience. A program sees no field.
- A String value is the address of its bytes; its header is the declared
  fields, ending at that address; the bytes end in a NUL. One Rust rule
  (the Ptr leaf plus a header of the declared size) states this.

### How codegen reads it

A test writes `vyrn-frontend/src/prelude/layouts.rs` from the four
declarations, as the_built_in_impls_are_fresh writes built_in.rs from
std/types/builtins: no compile parses std, and the table costs no allocation. The
file holds, per type, the leaves in order and one named index per field:

```
pub mod array { pub const LEAVES: &[Leafy] = &[Ptr, I64, I64]; pub const DATA: usize = 0; pub const LEN: usize = 1; pub const CAP: usize = 2; }
```

shape_of's Array, Map, SmallArray and Str arms read LEAVES. Every
`l.fields[1]` on an array becomes `l.fields[array::LEN]`, and pop_at's
`(elem, 1)` becomes `array::LEN`. A field renamed or removed in std fails the
build at each reader, which is the refactor-by-type rule; the census of
literal layout statements falls to the engine rules.

std/runtime reads the same fields by name. Its array, map and string
functions take the header as a typed parameter (`xs: modify Array<UInt8>`)
instead of an Int32 address, and write `xs.len` instead of
`load64(src + 8)`. A modify aggregate crosses as its address, and std/runtime
holds no module state, so the callee uses the caller's address with no copy
(docs/compiler.md, the Values rule): the wasm type of the parameter does not
change. The element type is a stand-in: these functions read only the
header and take the stride as an operand, so one instance serves every T, as
today. That invariant goes in std/runtime's array comment.

### Operation bodies

An operation becomes a generic Vyrn body in std/runtime, reached through the
existing route: the std/methods declaration stays `intrinsic fn` with its
result clause, so the clause stays a counted postulate (the decision of
2026-11-29: the prover has no memory model), and its intrinsic_ops row is
Spec::Routes to the body. The body needs five typed intrinsics in std/runtime/memory,
which are the bottom the emitter keeps:
- `sizeOf<T>() -> Int32`, the stride;
- `loadAt<T>(addr: Int32) -> T` and `storeAt<T>(addr: Int32, v: consume T)`,
  which are load_elem and push_elem's store, encode_word2 included;
- `releaseAt<T>(addr: Int32)`, the release walk of one element (rel_body);
- `copyAt<T>(dst: Int32, src: Int32)`, the deep copy of one element
  (copy_body).

For example push, with the growth staying one shared, non-generic function:

```
export fn pushV<T>(xs: modify Array<T>, v: consume T) {
    if xs.len == xs.cap { arrGrow(xs, sizeOf<T>()) }
    storeAt<T>(xs.data + Int32(xs.len) * sizeOf<T>(), v)
    xs.len = xs.len + 1
}
```

### The hard part: speed, inline arm against call

An inline arm costs no call; a Vyrn body is a call per use unless something
inlines it. Facts:
- push already calls arrPush on every push and stores the element inline. A
  `pushV<T>` instance per element type is one call, a compare, a store and an
  increment, with arrGrow called only when full. Its fuel per push is about
  today's (same call count); its manifest bytes differ in every root that
  pushes (132).
- docs/compiler.md records that one extra call level on the map value paths
  cost 14 percent on k-nucleotide under wasmtime, and that they move "when
  the wasm route inlines runtime leaf calls".
- Fuel counts wasm instructions only; a call adds the call, its operand
  pushes and the return. Fuel does not license a speed claim; the bench table
  does.

So the order is: the toy first (push on Array<Int64> in the fuel programs),
measured with fuel, the bench table (interleaved, best of N, noise band) and
allocs. If it holds, the array family moves without an inliner. The Map paths
wait for either an inliner of small std/runtime leaf bodies in the core
builder (vyrn-lower, one engine, also used by + and bytes) or a measured
acceptance of the loss.

### Slice order

| Slice | What | Census and lines | Licence |
|---|---|---|---|
| S1 | Grammar: an intrinsic type takes an ordered field list. The four declarations. A test writes prelude/layouts.rs. shape_of and every R2/R3 literal read named indexes. R7's two heap numbers become exported runtime constants read through the same table. | Rust 223 to about 52 (R2 155, R3 4, four arms, R4 3, R7 2, R8 6 go; R1 rules, R5, R6 and the rest stay). Rust lines about +90 (grammar, reader, writer, table), about -25. | Manifest equal, fuel equal, allocs equal (the table is static), syntaxgate re-pinned for the four std roots, `vyrn check` corpus diff empty. |
| S2 | std/runtime's array, map, small-array and string functions take typed headers and read fields. arrPush(dst, src, stride) drops its dst: the emitter passes the same address twice today. | std/runtime 97 to 2 (the NUL and the + 9 block size stay as the String rule). Runtime lines about equal. | Manifest: rows move where a call loses an operand; each class explained from one wasm2wat diff. Fuel equal or lower per program, re-pinned. Allocs equal. |
| S3 | The toy: the five typed intrinsics, then push on Array<T> as pushV<T> routed from std/methods. | arr_rebuild's push arm and push_elem (about 60 Rust lines) go; runtime about +15. | Fuel per program within 0.1 percent or a stated Fuel-Budget with the bench gain beside it; bench table interleaved, best of 5, noise band stated, on both engines (wasmtime and wasm2c); allocs equal; the 132 moved rows explained by class. Stop and report if the bench loses. |
| S4 | The rest of the array family: pop, swapRemove, replace, reserve, clear, append, copyFrom, SmallArray push, toArray. | pop_at 58, swap_remove_at 40, replace_at 36, arr_rebuild 114, sa_to_array 43: about 290 Rust lines go, runtime about +90. | As S3. Witnesses w1 and w2 in C:/t/proof/witness/ stay accepted; postulates.tsv unchanged (the clauses stay on the intrinsic declarations). |
| S5 | String family: +, accumulator append, bytes, stringOf, stringFromBytes, slice. | str_join 54, append_in_place 77, bytes_of 20, string_of 22, string_from_bytes 25, str_range 54: about 250 Rust lines, most becomes thin glue over existing runtime functions. | As S3; 103 or more manifest rows. |
| S6 | Map family. Needs D8 answered. | map_* about 560 Rust lines, MapKey's 6 key-column statements go to one runtime declaration. | As S3, with k-nucleotide's bench as the deciding number. |
| later | Stream, fn value and task-block headers as declarations; copy_body and rel_body keep deriving per type and read named fields. | R2's remaining stream and task literals. | Manifest equal. |

S1 and S2 write the same bytes, so they can merge on the strict licence.
S3 is the measurement; S4 to S6 are gated on it.

## 4. Decisions the design needs

D1. The licence for moving an operation. "Manifest equal" cannot hold for any
operation that becomes a call. Recommendation: S1 and S2 hold the strict
licence; an operation slice holds fuel equal or lower per program (or a
declared Fuel-Budget with a bench gain), the bench table within noise on both
engines, allocs equal, and rewrites the manifest with every moved row
explained by class.

D2. The form of a layout declaration. Options: an ordered field list on
`intrinsic type`, or a plain record in the home module. A record sorts its
fields by alignment and name, which reorders Array, Map, SmallArray and
String's headers and moves every row. Recommendation: the ordered field list
on `intrinsic type`; it is not a record.

D3. String's header. Recommendation: `export intrinsic type String { len:
UInt32, cap: UInt32 }`, with one stated rule that the value is the address
past the header and the bytes end in a NUL. The rule that `cap` all ones marks
a data-segment literal stays a comment on the declaration and on literal().

D4. Where the written table lives. Recommendation:
vyrn-frontend/src/prelude/layouts.rs, written by a prelude test beside
built_in.rs, with one named index constant per field. The emitter names
fields by these constants, never by a string, so the std-names census does
not grow.

D5. How std/runtime reads a header. Options: typed parameters
(`xs: modify Array<UInt8>`, an erased element type), or a view intrinsic
`view<T>(addr) -> modify T`. Recommendation: typed parameters; no new
intrinsic, and the parameter's wasm type is the same i32. The erased element
is stated once in std/runtime.

D6. How an operation reaches its Vyrn body. Recommendation: keep the
`intrinsic fn` declaration in std/methods and its postulated clause; its
intrinsic_ops row becomes Spec::Routes to the generic body in std/runtime.
The route name is written into a table from std (a route declared beside the
intrinsic), so it is not a new Rust string row. If the lead prefers the
existing routed rows (fs$readFile style), std-names grows by one per
operation, about 20; I recommend against.

D7. The typed memory intrinsics. Recommendation: sizeOf<T>, loadAt<T>,
storeAt<T>, releaseAt<T> and copyAt<T> in std/runtime/memory, fenced to std/runtime like
the rest of std/runtime/memory. Nothing below them moves.

D8. Inline or call. Recommendation: no inliner before the S3 measurement. If
push holds, the array and string families move as calls. The Map paths wait
for an inliner of std/runtime leaf bodies in the core builder, decided on
k-nucleotide's bench, or stay emitted. I need the lead's yes before writing
an inliner: it is a new engine piece, not part of this track.

D9. What stays in Rust. Recommendation: the sum rule (tag word, slots,
payload_boxed), the record rule, ArrayN, the fn value, the task block and
Stream stay engine rules in this track. They are rules over every type or
layouts no std module declares. Stream can get a declaration later.

D10. The two runtime heap numbers (476, 8768) duplicated in direct.rs and
wasm.rs. Recommendation: std/runtime declares them as module constants and
the same written table carries them, in S1. Done as fields: `std/runtime` states
its words as the `intrinsic type Heap`, so no number is written twice.

D11. The map key column (kind 0, 1, 2 and the stride 4, 8, klen), stated in
MapKey and in mapKeyStride. Recommendation: std/runtime is its home and the
table carries it, in S6 with the map family.

## What is verified, tested, assumed

- Verified: the census and reach counts are the scripts' output on
  089806c6c; nbody and knucleotide's runtime calls from emit-wat.
- Tested: nothing; no code changed.
- Seems right: that std/runtime holds no module state (no top-level `let`
  in std/runtime.vyrn), so a modify header parameter costs no copy. S2 checks
  it in the manifest.
- Guess: the line estimates per slice, and that pushV<T> costs about
  today's fuel per push. S3 measures it.
