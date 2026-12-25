# The backlog

Open defects and features that tracks found and no pull request has closed. An item names the file or the command that shows it open; a witness program is written out where one line holds it. An item leaves this file with the pull request that closes it (AGENTS.md, How a track runs). Work with a design behind it lives in `ROADMAP.md`, and the proof plan in `docs/proofs.md`; neither is restated here.

Each item was checked against main at cbe254f on 2026-12-17, with `vyrn` built from that commit. Where no blocker is named, none is recorded: the item waits only for a track.

## Language

- `for i in a..b`. Open: `for i in 0..10 { }` is refused with "expected LBrace, found `..`".
- Typed lambda parameters. Open: `ap((x: Int64) -> x + 1)` is refused with "expected RParen, found `:`".
- A block lambda passed to a generic parameter. Open: `ap(x -> { let y = x * 2 return y })`, with `fn ap<R>(f: fn(Int64) -> R) -> R`, is refused with "cannot infer the return type of a block-bodied lambda passed to a generic `fn` parameter".
- `==` on records and enums. Open: `p == q` over `type P = { a: Int64, b: String }`, and `x == B` over `type E = enum { A(Int64), B }`, are refused without an `impl Eq`. Blocked by a decision: derive `Eq` by structure, or keep it written.
- A literal bound by `let` keeps its fixed size. Open: `let xs = [1, 2, 3]` then `sum(xs)`, with `fn sum(xs: Array<Int64>)`, is refused with "found Array<Int64, 3>", although the literal table of `docs/language.md` says a literal becomes `Array<T>` where the context wants one. Blocked by a decision: whether a binding's later use is its literal's context.
- The `x` flag of a regular expression, whitespace and comments in a pattern. Open: `std/regex.syntax` and `std/regex.vyrn` have no such mode. Blocked by a grammar design.

## Safety and effects

- Per-dependency capability limits in `vyrn.json`. Open: the manifest's key table in `docs/tooling.md` (Packages, `vyrn.json`) has no such key; only `artifacts` sets a capability floor.
- Effect rules between modules: module A may not reach module B. Open: no manifest key or check states one.
- A checked `mut fn`. Open: `docs/language.md` says of `mut fn`: "Nothing checks it".
- Effects in hover. Open: the hover in `vyrn-frontend/src/symbols.rs` reports only `waits` of a function's effect set.
- Plugins loaded at run time as wasm modules with host functions given explicitly. Open: no plugin host in `std/` or `docs/`.

## Checker and diagnostics

- Refusals at column 0. Open: 257 lines of the corpus's expected output sit at column 0, against 557 with a column: `git ls-files '*.stderr' '*.err' | xargs grep -hE '^[^ ]+\.(vyrn|vyx):[0-9]+:0: ' | wc -l`. The largest group is `` `self` may not be moved out of its `release` `` (16 lines); `StoreUnderHole` is one more (`eat(consume p.xs)` then `p.xs[0] = "b"` reports at 6:0).
- The expected side of a parse refusal prints the Rust token name. Open: "expected LBrace", "expected RParen", "expected Gt" (the `for`, typed lambda and `any P` witnesses above). The found side prints the source text. The written std parsers share the names.
- An operator whose impl is refused adds an internal error. Open: `impl Add for V { fn add(self, o: V) -> Int64 { .. } }` and `v + v` print the impl's refusal, then "the core cannot state a comparison no impl member answers `add`" for the body that adds.
- One bad `match` arm gives three refusals. Open: `Some(x) => x +,` reports at 3:23, then `=>` at 4:14 and a stray `}` at 6:1.
- A comparison with `None` does not take its type from the other side. Open: `if f() != None`, with `fn f() -> Option<Int64>`, is refused with "cannot infer the type of `None`" at 5:15.
- A refused `if` condition hides the typed refusals of its body. Open: in `if nope() { let y = g("s") }`, with `fn g(x: Int64)`, only `nope` is reported; the same body under `while bad2` reports its argument mismatch.
- `vyrn check` reads a `.vyx` file as Vyrn. Open: `vyrn check x.vyx` on a template prints one "expected `fn` ... at top level" refusal per token (22 for a one-line template).
- A join of two refinement types prints its base. Open: `let x = if b { p } else { a }` with `p: Port`, `a: Age`, then `let y: String = x`, says "initializer is Int64", not `Port | Age`.
- An enum is spelled by its structure in the `==` refusal: "found enum { A, B }", not `E`.

## Prover

- A difference with a lower bound is not exact for `Int64`. Open: `fn f(n: Pos) -> Nat { return Nat(n - 1) }`, with `Pos` `value > 0` and `Nat` `value >= 0`, keeps the check: `vyrn why --cost` says "`n` is a parameter, so the function cannot know what its callers pass". `x - c`, with `c > 0`, is exact where the lower bound shows `x >= MIN + c`; no upper bound is needed. `x + c` is symmetric.

## Lowering

- A generic record with a `where` does not build where its rule is checked at run time. Open: with `type Two<T> = { a: T, n: Int64 } where n <= 3`, `let a: Two<Int64> = Two { a: 1, n: k }` passes `vyrn check`, and `vyrn run` prints "no lowering for the body of `main` the core did not state". `ctor::constructors` writes no constructor for a generic declaration.
- A generic refinement type. Open: `type NonEmpty<T> = Array<T> where value.length > 0` is refused with "`NonEmpty` is a refinement type, so it takes no type parameter `T`", because no value could be given to it. The same constructor `ctor::constructors` does not write opens this and the row above.
- An operator coerces no variable into a refinement operand. Open: with `type Pos = Int64 where value > 0` and `impl Mul for M { fn mul(self, k: Pos) -> M { .. } }` as `M`'s one impl, `m.mul(n)` for an `n: Int64` checks `n` at run time as any argument, and `m * n` is refused with "no `impl Mul for M` takes Int64". A literal works in both. `Checker::read_literal` is where the operand would be read; the core then has to check it where it lowers the operator.
- The core binds a copy for each `&&` of a condition. Open: `vyrn emit-lowered` of `if a > 0 && b > 0 && a < b` writes `let @t5 = @t2` and `let @t7 = @t1`.

## One home

- A place's root is walked four times: `vyrn-lower/src/core.rs` `root_name`, `kernel.rs` `root_of`, `elide.rs` `place_root`, `provenance.rs` `place_root`.
- `std/contract.vyrn` `isTypeParam` states `parser::is_member_type_param` a second time; its comment says it mirrors it.
- `vyrn-frontend/src/migrate.rs` (149 lines) rewrites the leading-bar enum form for `vyrn fix`, and its doc says to delete a rewrite once no maintained source holds its spelling. None does: `git grep -nE '^\s*(export )?type \w+(<[^>]*>)? = \|'` over `*.vyrn`, `*.vyx` and `*.md` finds nothing. Nothing blocks the deletion.
- `VyrnNode.rule` is a `String` (`vyrn-frontend/src/gen.rs`, `Expr::str(n.rule)`), so a misspelt rule name compiles.
- `VyxTemplate` holds `err` beside its nodes (`std/vyx.vyrn`), not a sum of the two.
- `Program.seen` is a public field (`ast::Program`).
- The doc of `arena_route` (`vyrn-codegen/src/direct.rs`) names `Gen::str_alloc`, which the tree does not define.
- Bytes above 0x7F outside the tests: `vyrn-lower/src/factcert.rs` (2 lines) and `vcgen.rs` (1 line).

## Standard library

- Padding counts bytes. Open: `padStart` and `padEnd` pad "to `len` bytes" (their docs in `std/strings.vyrn`). `ROADMAP.md` holds the character-position API.

## Tooling

- Doc tests: the examples in `///` comments are not run. Open: `docs/tooling.md` names none; `vyrn doc` only renders them.
- Source maps from wasm to `.vyrn` lines. Open: nothing in `compiler/` or `docs/` writes one.
- The playground's colours. Open: `site/public/css/01-base.css` states five syntax roles (`--syn-kw`, `str`, `com`, `type`, `num`), not one hue per role (function, variable, property, parameter, variant, constant, operator, punctuation, escape); and no semantic token reaches the playground (`git grep semantic` over `vyrn-play/src` and `site/public/play*.js` is empty). The palette was deferred by Max on 2026-11-20.
- The playground's keymap. Open: `site/public/play-keys.js` binds Ctrl+D, Ctrl+Y, Ctrl+/ and Ctrl+Shift+Up/Down; none of Ctrl+B, Ctrl+Q, Ctrl+P, Alt+Enter, Ctrl+Alt+L, Ctrl+G, Ctrl+E, Shift Shift, nor bracket matching.
- The playground's explorer has no tree keyboard navigation: no `role="tree"` or `treeitem` in `site/public/play*.js`.

## CI

- No job has a timeout. Open: `grep -c timeout-minutes` is 0 in `ci.yml`, `site.yml` and `release.yml`, so a dead runner holds a job for GitHub's six hours (#226 waited 33 minutes on one). And `vyrn-lsp/tests/lsp_e2e.rs` waits on the server's child process with no bound, in three places.

## Repository size


## Generalize audit

The rule the audit applies (Max, 2026-12-11): no special type, and no rule that names one type, member or word. A mechanism generalizes, so every type gains it.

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

- Std checked once, the stored core (row 1, slice 4b). A warm build still parses, types and places every reached std body: no core body is stored (`git grep -n -i 'core bod' compiler/vyrn-frontend/src/artifacts.rs` prints nothing). Estimated warm build 0.95 to 0.99 (BC, #261), a guess until 4b measures its own codec. The probe of a binary codec on site/export's rows decides it.
- Cost per reached std function (row 1a). 5.3 allocations per `vyrn check` after #430. Left, each a type change: `Function.params` inline (it is `Vec<Param>`, `compiler/vyrn-frontend/src/ast.rs`), `Judgment.frames` and its state vectors (`compiler/vyrn-frontend/src/movecheck.rs`), the placer's effects. Measure with `compiler_scaling` and `check-allocs.sh`.
- Eisel-Lemire for large exponents (row 6). `pow5` covers `k` in 0 to 27 only (`std/num.vyrn`), so 1,421 of 12,416 random-bit doubles take the digit path, about 6.0G fuel on FJ's input. Needs a 1,302-word power table, which Vyrn spells only as a constant-table form (a user decision) or a homed `pow5x128` intrinsic.
- Regex literal prefilter (row 14). `nextMatch` runs the DFA from every start with no literal scan first (`std/regex.vyrn`). Rust `regex` and Hyperscan get most of their lead from memchr, memmem and Teddy. Needs a bench first: regexredux plus a rebar slice, with Bun and Node beside.

## Const generics, higher-kinded and value types (`docs/design/hkt.md`)

Slices 1 to 5, 7, 8, 11 and 12 have landed: `ConstInt`, `SmallArrayCapacity` and `SmallArrayCapacityType` are gone; `KindMismatch`, `ConstOutOfRange`, `InlineTooLarge`, the `Ctor*` refusals, `ValueArgNotName` and `ValueWriteBreaks` are rules (`compiler/vyrn-frontend/src/rules.rs`); `Mappable`, `Filterable`, `Zip`, `Chain` and `Traverse` are prelude protocols.

- Slice 9, one home for value types. `core::check::Promise` (`compiler/vyrn-frontend/src/core/check.rs`) still judges a `let` clause apart from value types, and `Promise` has 21 references in 8 files. Delete the Promise path and the parameter-clause carrier, licensed by a byte-equal corpus diff, fnverdicts, whyproofs and canon.
- Slice 10, the remaining `Type` variants. `Order`, `Elem` and `Logger` are still variants (see the generalize audit above). `SmallArrayNeedsCapacity` stays in the grammar (`vyrn.syntax`); the design replaces it with a kind refusal.
- Slice 6, the layout-relevant classification and the hidden argument: not checked. Shows open or closed only with a probe of a generic over `N` in wasm2wat.

## Decouple (`docs/design/decouple.md`)

Steps 1, 2 and 4 have landed: `std-names.tsv` and `postulates.tsv` pin the counts, `intrinsic fn` carries signatures and effects, `KNOWN_PROTOCOLS`, `language_defines`, `HOST_EXTERNS`, `FROM_STD`, `MOVED_TO_STD` and `GEN_ATOM_OVERRIDES` are gone (`git grep` prints nothing).

- Std names in Rust. `compiler/vyrn-cli/tests/pins/std-names.tsv` counts 326 names: vyrn-frontend 194, vyrn-codegen 46, vyrn-lower 31, vyrn-cli 20, vyrn-syntax 15, vyrn-genwasm 9, vyrn-play 4, vyrn-lsp 3. The census only shrinks; the end state is the engines alone.
- The builtin rows. `postulates.tsv` counts 98 prelude rows and 10 postulated clauses. `prelude::ShapeMap` keeps a shape per builtin (`Pushes`, `Appends`, `DropsLast`, `SwapsOut`, `prelude.rs`), read from `RESIZES` (`compiler/vyrn-frontend/src/prelude/resizes.rs`); the decision of 2026-12-03 kept only `copy` and `bytes` there. `effects::RUNTIME_ATOMS` names `runtime$malloc` and `runtime$trap` (`compiler/vyrn-frontend/src/effects.rs`).
- Step 5, runtime layout from records: see the layout section.

## Backends (`docs/design/backends.md`)

Prep tracks 3 to 7 have landed: `free` tells a literal and an arena block by the class word (`std/runtime.vyrn`); layout lives in `compiler/vyrn-frontend/src/layout.rs`; builtin rows state length effects (`prelude/resizes.rs`); the heap starts at `STATICS_LIMIT` (`compiler/vyrn-codegen/src/wasm.rs`); Winch was measured and declined (`docs/decisions.md`, "No Winch for `vyrn run` or `vyrn test`").

- The awaiting arena as two words (prep track 2). `arenaSwap` packs the chunk in the low half of an `Int64` and the next free byte in the high half (`std/runtime.vyrn`). Licence: manifest rows explained, residue, fuel.
- Arenas from Goose (section 3, stages 2 to 4). `arrPush` grows by copying into a new block with no arena-top test (`std/runtime.vyrn`), and `arena_route` serves only a written `region` (`direct.rs`). Arena-top growth, placer-assigned scope arenas, then destination arenas, each licensed by allocs, fuel, the residue ratchet on both engines, shapesweep and the bench table.
- The native route and the pointer-width `Addr` type (prep track 1). No `type Addr` in std (`git grep -n 'type Addr' std` prints nothing). Max decided on 2026-12-09: LLVM textual IR through clang, replacing wasm2c when it wins, and no LLVM work yet. Track 1 waits for that work to start.
- Live reload for `vyrn dev` (section 4). Append-only data addresses and a layout fingerprint; today a rebuild restarts the instance (`docs/decisions.md`, "A `vyrn dev` rebuild restarts the server instance").

## Runtime layout from declarations (`docs/design/layout.md`)

S1 and S2 have landed: `prelude/layouts.rs` is written from the declarations, and `std/runtime` reads headers by part name (`load64At(h, "Array.len")`, `std/runtime.vyrn`). `compiler/vyrn-cli/tests/pins/layout-facts.tsv` holds R2 at 57 and R3 at 0, against 155 and 4 in the baseline.

- R7, the runtime heap numbers. `ARENA_ON = 476` (`direct.rs`) and `HEAP_HEADER_BYTES = 8_768` (`wasm.rs`) restate `std/runtime`'s heap map; decision D10 moves them to the written table.
- S3 to S6, operations as std bodies. `pop_at`, `swap_remove_at`, `replace_at`, `arr_rebuild`, `push_elem`, `sa_to_array`, `str_join`, `append_in_place`, `bytes_of`, `string_of`, `string_from_bytes`, `str_range` and 17 `map_*` functions are still emitter arms in `direct.rs`. Parked on 2026-12-05: `pushV` lost on wasm2c and wasmtime (revcomp +13 to +29 percent) because wasmtime inlines nothing, and D8 decided against an emitter inliner. Reopens with a measured route that keeps a call per operation within the bench table's noise band.
- R8 and V, the map key column. `layout-facts.tsv` counts 8 statements in Rust and 4 in `std/runtime`; D11 gives the column one home with the map family (S6).
- R5 and R6, the sum tag word and literal block bytes: 21 and 13 in `layout-facts.tsv`. The sum rule stays an engine rule (D9); a literal that restates a header size is a defect.

## Regex (`docs/design/regex.md`)

Tracks T1 to T4 landed. The fifth track the user added on 2026-11-27 did not.

- `\p{..}` and `\P{..}` classes over generated Unicode tables, with the wasm size measured (decision Q4). Open: the grammar rule `regexForeign` in `std/regex.syntax` raises `PropertyClass`.
- `(?i)` folds full Unicode case, from the same tables (decision Q8). Open: both builders fold ASCII only (the module doc of `std/regex.vyrn`, the flags doc in `compiler/vyrn-frontend/src/regex.rs`).
- A capturing group inside a lookaround (decision Q7). Open: refused as `lookCapture` (`std/regex.errors/en.json`), and the `std/regex` line of `docs/decisions.md` says so.
- `replaceAll` reads `$1` and `${name}` in its replacement (decision Q11). Open: the doc of `replaceAll` in `std/regex.vyrn` says "`$1` is two characters, not a group".

## Builtins into Vyrn (`docs/design/builtins.md`)

S1 and the gaps G1 and G9 landed: `charCount`, `parse`, `lineAt` and `colAt` left the table, `old(e)` reads a value at a call's start, and `assert` takes its caller's line (`std/assert.vyrn`). `grep -cE '^\s+(b|ctor|mem|splat|op|view|unary)\("' compiler/vyrn-frontend/src/prelude.rs` counts 102 rows, against the design's 123, plus the five `ast::LOG_LEVELS`. Each open item names its rows in `prelude::table`.

- S2: `@str` written in std, and `Spec::Renders` deleted. Open: rows `@str` and `print` hold `Spec::Renders`.
- S3: the I/O rows become declarations with their effects, and `effects::RUNTIME_ATOMS` folds into them. Types-ns Q5 spells them `Stdin.readLine()`, `Stdout.write(b)` and `Process.args()`. Open: rows `args`, `readLine`, `writeStdout` and `logger`, and `RUNTIME_ATOMS` in `compiler/vyrn-frontend/src/effects.rs`.
- S4: generator imports, entries and the reflection rows as declarations. Open: rows `toJson`, `moduleInterface`, `moduleCode` and `lex`.
- S5: the single instructions as bodiless declarations in `std/simd` and `std/bits`. Open: the `mem("@f32x4Load", ..)` rows and the `unary` rows `@clz` and `@sqrt`.
- S6: G2, strict order from `<=` and `!=` with a certificate kind, and G3, a capacity term. Open: `git grep -n -i 'strict\|Cap(' compiler/vyrn-lower/src/facts.rs` prints nothing.
- S8: G4, core inlining of marked std functions. Open: `git grep -n -i inline compiler/vyrn-lower/src/core.rs` names no such pass.
- S9 and S10: `push`, `reserve`, `append`, `clear`, `copyFrom` and `swapRemove` in Vyrn over the primitives, with G5 `sizeOf` and G7 merged bodies. Open: rows `@push` to `@copyFrom` and `@swapRemove`, and `prelude::ShapeMap`.
- S11: the String primitives, and `@concat`, `@strAppend`, `bytes`, `stringOf` and `stringFromBytes` in Vyrn. Open: those five rows.
- S12: `Map<K, V>` as a Vyrn record over arrays, held to parity (decision Q5). Open: `export intrinsic type Map<K, V>` in `std/map.vyrn`, and rows `@has`, `@remove` and `@keys`.
- S13: `Box<T>`, streams and tasks over the primitives. Open: rows `fromArray`, `fromStep`, `boxStream` and `pullAt`, and the `task$` rows.
- S14: G6 `exchange`, G8 extern buffers, the allocator proved over typed blocks (decision Q3), and `addr` and `adopt` deleted. Open: both are `intrinsic` in `std/mem.vyrn`. Until S14 lands, the allocator is the one stated postulate.

## Functions attach to their types (`docs/design/types-ns.md`)

The rule landed: `T.f` and the receiver fallback through `prelude::TYPE_HOMES`, `TypeLacksFunction`, `DeclaredByBothLinked`, one std module per scalar, `print` from `std/io`, and `panic`, `assert` and `assertEq` from `std/assert`.

- `Map`, `Option`, `Result`, `Stream` and `Task` are imported like any other type, and the slice that moves them counts and rewrites their call sites (decided 2026-11-27). Open: `docs/decisions.md` keeps "ambient use stays legal" for `Option` and `Result`, and `vyrn check` accepts a file that names `Option`, `Result` and `Map` with no import.
- `readLine`, `writeStdout` and `args` move to `std/io` and `std/process` (Q5). Open: the S3 item above.

## Proofs are ordinary code (`docs/design/proofs-r.md`)

Slices 1 to 6, 8 and 11 landed, and so did question 7's clause on a part of a part: `std/proof.vyrn` is gone, `vyrn why --proofs` and `--uses` exist, loops state invariants and measures, a result clause reads `old(e)`, and the proof glyph has a hover. The stage 3 theorems of `docs/proofs.md` reversed this design's rule of no `prove` block; `docs/proofs.md` holds that item.

- Slice 7: `counter_loop` deleted, and a counter loop judged by an inferred measure (recommendation 10a). Open: `elide::counter_loop` exists, and the kernel line of `docs/decisions.md` reads it.
- Slice 9: measured recursion, `decreases(m)` on a function. `docs/design/proofs.md` needs it too, for a logic definition that recurses on no enum. Open: `vyrn check` refuses `fn down(n: Int64 where value >= 0) -> Int64 where decreases(n)` with the result clause sentence, and `docs/language.md` says "A recursive lemma runs: no measure shows that its recursion ends".
- Slice 10: `/`, `%`, masks and shifts by a literal in a clause. Open: `vyrn check` refuses `fn lo(n: Int64 where value % 2 == 0)`, and the sentence allows only "sums and literal multiples".
- An array of 1 GiB cannot grow by `push` or `append`: doubling asks `malloc` for 2 GiB and the 16-byte header, though the greatest block has room for 2 GiB less 16. `reserve` reaches it (`the_longest_array_is_sixteen_below_two_to_the_31`). Open: `arrPush`, `arrAppend` and `strAppend` in `std/runtime` double without that limit, and code there reaches every program, so measure its bytes. `LEN_MAX` could then be 2^31 less 16, and `Int32(xs.length)` exact.
- Slice 12: a quantifier in a type's rule, with its own design first. Open: rule `BoundedForm` in `compiler/vyrn-frontend/src/rules.rs` admits a quantifier only in a loop invariant or a result clause.

## Parked

- View values: `t::A` as a value of a view type, and `-> some A`. Open: `let v = t::A` is refused with "`t::A` names the protocol of a method call and is not a value". Blocked by a program that needs one (Max, 2026-11-05).
- The GPU route: `docs/design/devices.md`, then the browser through WGSL. `std/kernels` has `fill` on a GPU and on CPU threads, over Vulkan (`gpu.c`). Open: `map` and `reduce`, after a measurement of `fill` on both; an integrated GPU that computes `Float32` exactly beside a discrete one that does not, which `FloatGpu.open()` passes by; a record or a union in a kernel; a check of a type's `where` rule there, and of a `where` clause that adds; a `Float32` division and a conversion from `Float32`, which Vulkan leaves inexact and a kernel could compute with integers; the `packed` and `emulated` forms, which WebGPU needs because naga 31 refuses 8-bit storage and WebGPU 64-bit integers. No CUDA or HIP (Max, 2026-12-24).
- The first pre-release, `v0.1.0-alpha.1`. Open: the remote has no tag (`git ls-remote --tags origin`); `docs/releasing.md` names it. Blocked by Max.
