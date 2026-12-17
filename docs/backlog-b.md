# Backlog, part B: the generalize audit, the optimization list and four designs

Open items from the audit of 2026-12-11 (rules stated for one type, one member or one word), the optimization list, and the designs hkt, decouple, backends and layout. Each item was checked against main at cbe254f on 2026-12-17, and each names the file or command that shows it open. An item no file on main shows open was left out. The lead merges this file into `docs/backlog.md`.

The rule the audit applies (Max, 2026-12-11): no special type, and no rule that names one type, member or word. A mechanism generalizes, so every type gains it.

## Generalize audit

Closed on main, so not listed below: String is a refinement type of `std/strings` (#454); `sorted` and `strict` are order predicates any clause may state, read by shape (`core::check::Word` is any predicate `orders.pred` names, #482); `?` goes through `Fallible` for every type (`impl Fallible for Option<T>` in `std/option.vyrn`, refusals `TryOperand` and `TryFailureMismatch` in `rules.rs`); the `plays_role` cut is a role list (`prelude::UNSPELLED`) that holds `FromString` and `Contains`; Option, Result and Map keep their `Mappable`, `Chain` and `Foldable` impls in their homes.

- String keeps a length word and a protocol of its own. `prelude::BYTE_LENGTH` and `measured_by` (`compiler/vyrn-frontend/src/prelude.rs`), `impl Bytes for String` with `byteLength` (`std/builtins.vyrn`), `TAG_STR` (`compiler/vyrn-codegen/src/lib.rs`), and `str_dup` and `str_len` in `direct.rs`. A String is an `Array<UInt8>`, so its byte count is the array's `length` and `bytes` is an identity. The `Hashable` key rewrite is under "Map keys" below.
- A measure is a word, not a member. `is_length` decides by spelling, "because a core place carries no type" (`prelude.rs`), and 29 references in 9 files call it (`git grep -c is_length compiler`). The general form: a measure is any pure `-> Int64` member whose result clause defines it, and a core place carries the member. Map, String, `Iterate.size` and a user `Ring.size` gain it.
- The checker types 13 builtin calls by name. `name == "assertEq"`, `"blackBox"`, `"@push"`, `"unboxStream"`, `"pullAt"`, `"@pop"`, `"@swapRemove"`, `"@replace"`, `"@toArray"`, `"@concat"`, `"@copy"`, `"@copyFrom"`, `"@has"`, `"@remove"` (`compiler/vyrn-frontend/src/checker.rs`). Each is declared once in std as an `intrinsic fn` member, so the call can be typed through its declared signature. No wasm moves; 8 refusal rows merge into the generic argument and receiver refusals.
- Map keys have codegen kinds. `enum MapKey { Bytes, I64, Pack, Impls }` (`compiler/vyrn-codegen/src/direct.rs`); a heap key goes through its impls (`02005a3`), the others do not. The general form: the map calls the key's `Hashable` and `Eq` for every key type, and a packed-bytes hash is one std impl. Max decided on 2026-12-17 to rewrite that decision: every key hashes through its `Hashable` impl, and String keeps its speed because its impl is fast, not because the map names it.
- Five SIMD constructors. `Intrinsic::{F32x4, I32x4, F64x2, Mask32x4, Mask64x2}` (`compiler/vyrn-frontend/src/ast.rs`). The doc on `Mask64x2` says Vyrn has no const generics; const generics landed, so the comment is false. The general form is `Simd<T, N>` and `Mask<W, N>` with a consteval width check. Max decided on 2026-12-17 to rewrite the decision in `docs/decisions.md` that accepts the five: one vector type over a const length, such as `Simd<T, N>`.
- Stream is still named in two walks. `contains_fn` skips a `Stream<T>`'s element (`checker.rs`), and the impl walk names it (`compiler/vyrn-frontend/src/declared.rs`). `impl MustUse for Stream<T>` is in `std/builtins.vyrn`, so the rest of finding 7 has landed. `holds_task` in codegen stays (lead, 2026-12-12).
- The grammar names the types. `&('Stream' / 'Task' / 'Array' / 'SmallArray' / 'Map' / 'Option' / 'Result' / ... / 'Readonly') Constructor` and the `SmallArray` alternative with `SmallArrayNeedsCapacity` (`compiler/vyrn-syntax/vyrn.syntax`); `RedefinesBuiltinType` names `"Int64" | "Bool" | "Unit"` (`checker.rs`). `Readonly<T>` parses to `T` (`compiler/vyrn-frontend/src/parser.rs`) and goes. The general form is one rule, `TypeName ('<' TypeArg (',' TypeArg)* '>')?`, resolved against declarations.
- SmallArray is an intrinsic. `Intrinsic::SmallArray`, 56 references outside tests. The general form is a std record over `Array<T, N>` and one primitive for an uninitialized place. Max decided on 2026-12-17 to rewrite the decision in `docs/decisions.md` that keeps it built in: SmallArray becomes a std type over const generics and inline arrays.
- std/order and its element type are `Type` variants. `Type::Order` and `Type::Elem` (`ast.rs`); `order.rs` is 696 lines. Needs a design: orders as values of a std sum passed as const arguments is the candidate.
- `Logger` is a `Type` variant. `Type::Logger` (`ast.rs`), 20 references. It becomes an `intrinsic type` in `std/log`, as the same rule of `docs/decisions.md` requires of every supplied type.
- Two home tables. `prelude::TYPE_HOME_BUILT_FNS` beside `TYPE_HOME_FNS` (`prelude.rs`), and `impl Mappable for Validation<_>` still sits in `std/arrays.vyrn`. One table, and every impl in its type's home.
- An array literal narrows to the growable Array. `fn growable` (`checker.rs`). The general form is a literal protocol, as `FromString` is for strings.
- Three impl-key functions. `types::type_key`, `home_key` and `built_in_key` (`compiler/vyrn-frontend/src/types.rs`). Every type's key is its declaration's name.
- Protocol implication is a table. `const CHAIN: [Role; 3] = [Role::Num, Role::Ord, Role::Eq]` in `prelude::grants` (`prelude.rs`). Max decided on 2026-12-17: neither keep nor drop it. Add protocol requirements as a general feature: `protocol Ord: Eq` and `protocol Num: Ord` declared in std, and the checker derives what a bound grants from those declarations for any protocol, a user's included. Witness: a user protocol that requires `Show`. Delete `CHAIN`; `T: Num` keeps working with no extra bound written.
Each of the three rewrites above (map keys, SIMD, SmallArray) has a speed or size reason behind it today, so each shows fuel, allocations and wasm size equal to or better than main, or states a budget with its reason (Max, 2026-12-17).
- Small word tests:
  - `["at", "atSet", "nth"].contains(..)` in `check_optional_place` (`checker.rs`): read the `Index`, `IndexStore` and `Iterate` members.
  - `"clear"` and `"reserve"` dispatch on the name (`direct.rs`): use the `intrinsic_ops` route column.
  - `callee == "@copy" || callee.starts_with("Copy$")` and `callee == "@str"` on a String (`compiler/vyrn-frontend/src/core.rs`): the `Copy` and `Show` role members.
  - The codable alias `Intrinsic::Map => Some("Map")` (`checker.rs`): any generic type whose arguments are codable.
  - `Ty::Array` is the one constructor a prelude signature may spell (`prelude.rs`): `Ty::App`.

## Optimizations

Closed, so not listed below: row 7 (#424, shared names); row 15, byte classes (`fn byteClasses` in `std/regex.vyrn`); rows 1b, 1c and 8a (closed with counts); the declined stored rows for generator outputs (SO, 2026-11-14). Left out for want of a file on main that shows them open: rows 2, 2b, 3b, 4, 8, 9, 10 (the server memoizes through `Session`, `compiler/vyrn-lsp/src/main.rs`), 11, 12 and 13. Each needs a measurement on main before it returns.

- Std checked once, the stored core (row 1, slice 4b). A warm build still parses, types and places every reached std body: no core body is stored (`git grep -n -i 'core bod' compiler/vyrn-frontend/src/artifacts.rs` prints nothing). Estimated warm build 0.95 to 0.99 (BC, #261), a guess until 4b measures its own codec. The probe of a binary codec on site/export's rows decides it.
- Cost per reached std function (row 1a). 5.3 allocations per `vyrn check` after #430. Left, each a type change: `Function.params` inline (it is `Vec<Param>`, `compiler/vyrn-frontend/src/ast.rs`), `Judgment.frames` and its state vectors (`compiler/vyrn-frontend/src/movecheck.rs`), the placer's effects. Measure with `compiler_scaling` and `check-allocs.sh`.
- Eisel-Lemire for large exponents (row 6). `pow5` covers `k` in 0 to 27 only (`std/num.vyrn`), so 1,421 of 12,416 random-bit doubles take the digit path, about 6.0G fuel on FJ's input. Needs a 1,302-word power table, which Vyrn spells only as a constant-table form (a user decision) or a homed `pow5x128` intrinsic.
- Regex literal prefilter (row 14). `nextMatch` runs the DFA from every start with no literal scan first (`std/regex.vyrn`). Rust `regex` and Hyperscan get most of their lead from memchr, memmem and Teddy. Needs a bench first: regexredux plus a rebar slice, with Bun and Node beside.

## Const generics, higher-kinded and value types (design/hkt.md)

Slices 1 to 5, 7, 8, 11 and 12 have landed: `ConstInt`, `SmallArrayCapacity` and `SmallArrayCapacityType` are gone; `KindMismatch`, `ConstOutOfRange`, `InlineTooLarge`, the `Ctor*` refusals, `ValueArgNotName` and `ValueWriteBreaks` are rules (`compiler/vyrn-frontend/src/rules.rs`); `Mappable`, `Filterable`, `Zip`, `Chain` and `Traverse` are prelude protocols.

- Slice 9, one home for value types. `core::check::Promise` (`compiler/vyrn-frontend/src/core/check.rs`) still judges a `let` clause apart from value types, and `Promise` has 21 references in 8 files. Delete the Promise path and the parameter-clause carrier, licensed by a byte-equal corpus diff, fnverdicts, whyproofs and canon.
- Slice 10, the remaining `Type` variants. `Order`, `Elem` and `Logger` are still variants (see the generalize audit above). `SmallArrayNeedsCapacity` stays in the grammar (`vyrn.syntax`); the design replaces it with a kind refusal.
- Slice 6, the layout-relevant classification and the hidden argument: not checked. Shows open or closed only with a probe of a generic over `N` in wasm2wat.

## Decouple (design/decouple.md)

Steps 1, 2 and 4 have landed: `std-names.tsv` and `postulates.tsv` pin the counts, `intrinsic fn` carries signatures and effects, `KNOWN_PROTOCOLS`, `language_defines`, `HOST_EXTERNS`, `FROM_STD`, `MOVED_TO_STD` and `GEN_ATOM_OVERRIDES` are gone (`git grep` prints nothing).

- Std names in Rust. `compiler/vyrn-cli/tests/pins/std-names.tsv` counts 326 names: vyrn-frontend 194, vyrn-codegen 46, vyrn-lower 31, vyrn-cli 20, vyrn-syntax 15, vyrn-genwasm 9, vyrn-play 4, vyrn-lsp 3. The census only shrinks; the end state is the engines alone.
- The builtin rows. `postulates.tsv` counts 98 prelude rows and 10 postulated clauses. `prelude::ShapeMap` keeps a shape per builtin (`Pushes`, `Appends`, `DropsLast`, `SwapsOut`, `prelude.rs`), read from `RESIZES` (`compiler/vyrn-frontend/src/prelude/resizes.rs`); the decision of 2026-12-03 kept only `copy` and `bytes` there. `effects::RUNTIME_ATOMS` names `runtime$malloc` and `runtime$trap` (`compiler/vyrn-frontend/src/effects.rs`).
- Step 5, runtime layout from records: see the layout section.

## Backends (design/backends.md)

Prep tracks 3 to 7 have landed: `free` tells a literal and an arena block by the class word (`std/runtime.vyrn`); layout lives in `compiler/vyrn-frontend/src/layout.rs`; builtin rows state length effects (`prelude/resizes.rs`); the heap starts at `STATICS_LIMIT` (`compiler/vyrn-codegen/src/wasm.rs`); Winch was measured and declined (`docs/decisions.md`, "No Winch for `vyrn run` or `vyrn test`").

- The awaiting arena as two words (prep track 2). `arenaSwap` packs the chunk in the low half of an `Int64` and the next free byte in the high half (`std/runtime.vyrn`). Licence: manifest rows explained, residue, fuel.
- Arenas from Goose (section 3, stages 2 to 4). `arrPush` grows by copying into a new block with no arena-top test (`std/runtime.vyrn`), and `arena_route` serves only a written `region` (`direct.rs`). Arena-top growth, placer-assigned scope arenas, then destination arenas, each licensed by allocs, fuel, the residue ratchet on both engines, shapesweep and the bench table.
- The native route and the pointer-width `Addr` type (prep track 1). No `type Addr` in std (`git grep -n 'type Addr' std` prints nothing). Max decided on 2026-12-09: LLVM textual IR through clang, replacing wasm2c when it wins, and no LLVM work yet. Track 1 waits for that work to start.
- Live reload for `vyrn dev` (section 4). Append-only data addresses and a layout fingerprint; today a rebuild restarts the instance (`docs/decisions.md`, "A `vyrn dev` rebuild restarts the server instance").

## Runtime layout from declarations (design/layout.md)

S1 and S2 have landed: `prelude/layouts.rs` is written from the declarations, and `std/runtime` reads headers by part name (`load64At(h, "Array.len")`, `std/runtime.vyrn`). `compiler/vyrn-cli/tests/pins/layout-facts.tsv` holds R2 at 57 and R3 at 0, against 155 and 4 in the baseline.

- R7, the runtime heap numbers. `ARENA_ON = 476` (`direct.rs`) and `HEAP_HEADER_BYTES = 8_768` (`wasm.rs`) restate `std/runtime`'s heap map; decision D10 moves them to the written table.
- S3 to S6, operations as std bodies. `pop_at`, `swap_remove_at`, `replace_at`, `arr_rebuild`, `push_elem`, `sa_to_array`, `str_join`, `append_in_place`, `bytes_of`, `string_of`, `string_from_bytes`, `str_range` and 17 `map_*` functions are still emitter arms in `direct.rs`. Parked on 2026-12-05: `pushV` lost on wasm2c and wasmtime (revcomp +13 to +29 percent) because wasmtime inlines nothing, and D8 decided against an emitter inliner. Reopens with a measured route that keeps a call per operation within the bench table's noise band.
- R8 and V, the map key column. `layout-facts.tsv` counts 8 statements in Rust and 4 in `std/runtime`; D11 gives the column one home with the map family (S6).
- R5 and R6, the sum tag word and literal block bytes: 21 and 13 in `layout-facts.tsv`. The sum rule stays an engine rule (D9); a literal that restates a header size is a defect.
