# Backlog C: the older designs, checked against main

Eight designs written between 2026-11-24 and 2026-11-28 were checked against main at cbe254f on 2026-12-17: annotations, builtins, fork, islands, record facts, regex, types-ns and proofs-r. An item stays here only where a named file or command on main shows it open (AGENTS.md, How a track runs). The pull request that closes an item deletes its line. The lead merges this file into `docs/backlog.md`.

Four designs left nothing open:

- Annotations: data and generator annotations, `@Opt { short }`, `@cli` and `@columns`, the spelled `derive(g, x)` retired, and the self-reflection refusal (the annotation line of `docs/decisions.md`, the `Opt` record in `std/cli.vyrn`, `examples/lib/bodies.vyrn`, refusal r109 in `compiler/vyrn-cli/tests/all/refusals.rs`).
- Fork: `fork f(x)`, `Task<T>` and the `std/task` library over it (the task lines of `docs/decisions.md`, `std/task.vyrn`, rows `ForkNotCall`, `ForkNoWait` and `ForkModify` in `compiler/vyrn-frontend/src/rules.rs`). A decision of 2026-11-25 made `Task<T>` releasable, in place of the design's must-use rule.
- Islands: `<S>Text`, `parsed<S>`, the island verdict, `lexer::literal_maps` and the editor's island runs (`gen::island_verdicts`, `gen::Written::islands`, `island_runs` in `compiler/vyrn-lsp/src/main.rs`, `paid` in `examples/dsl/calc.vyrn`).
- Record facts: option A, which drops a fact along the checker's coercions instead of by field name (`elide::Records::reach`, the record-fact line of `docs/decisions.md`, the `Zbook` witness in `compiler/vyrn-cli/tests/all/elide.rs`).

The other four keep open work, and their text is in `docs/design/`.

## Regex (`docs/design/regex.md`)

Tracks T1 to T4 landed. The fifth track the user added on 2026-11-27 did not.

- [ ] `\p{..}` and `\P{..}` classes over generated Unicode tables, with the wasm size measured (decision Q4). Open: the grammar rule `regexForeign` in `std/regex.syntax` raises `PropertyClass`.
- [ ] `(?i)` folds full Unicode case, from the same tables (decision Q8). Open: both builders fold ASCII only (the module doc of `std/regex.vyrn`, the flags doc in `compiler/vyrn-frontend/src/regex.rs`).
- [ ] A capturing group inside a lookaround (decision Q7). Open: refused as `lookCapture` (`std/regex.errors/en.json`), and the `std/regex` line of `docs/decisions.md` says so.
- [ ] `replaceAll` reads `$1` and `${name}` in its replacement (decision Q11). Open: the doc of `replaceAll` in `std/regex.vyrn` says "`$1` is two characters, not a group".

## Builtins into Vyrn (`docs/design/builtins.md`)

S1 and the gaps G1 and G9 landed: `charCount`, `parse`, `lineAt` and `colAt` left the table, `old(e)` reads a value at a call's start, and `assert` takes its caller's line (`std/assert.vyrn`). `grep -cE '^\s+(b|ctor|mem|splat|op|view|unary)\("' compiler/vyrn-frontend/src/prelude.rs` counts 102 rows, against the design's 123, plus the five `ast::LOG_LEVELS`. Each open item names its rows in `prelude::table`.

- [ ] S2: `@str` written in std, and `Spec::Renders` deleted. Open: rows `@str` and `print` hold `Spec::Renders`.
- [ ] S3: the I/O rows become declarations with their effects, and `effects::RUNTIME_ATOMS` folds into them. Types-ns Q5 spells them `Stdin.readLine()`, `Stdout.write(b)` and `Process.args()`. Open: rows `args`, `readLine`, `writeStdout` and `logger`, and `RUNTIME_ATOMS` in `compiler/vyrn-frontend/src/effects.rs`.
- [ ] S4: generator imports, entries and the reflection rows as declarations. Open: rows `toJson`, `moduleInterface`, `moduleCode` and `lex`.
- [ ] S5: the single instructions as bodiless declarations in `std/simd` and `std/bits`. Open: the `mem("@f32x4Load", ..)` rows and the `unary` rows `@clz` and `@sqrt`.
- [ ] S6: G2, strict order from `<=` and `!=` with a certificate kind, and G3, a capacity term. Open: `git grep -n -i 'strict\|Cap(' compiler/vyrn-lower/src/facts.rs` prints nothing.
- [ ] S8: G4, core inlining of marked std functions. Open: `git grep -n -i inline compiler/vyrn-lower/src/core.rs` names no such pass.
- [ ] S9 and S10: `push`, `reserve`, `append`, `clear`, `copyFrom` and `swapRemove` in Vyrn over the primitives, with G5 `sizeOf` and G7 merged bodies. Open: rows `@push` to `@copyFrom` and `@swapRemove`, and `prelude::ShapeMap`.
- [ ] S11: the String primitives, and `@concat`, `@strAppend`, `bytes`, `stringOf` and `stringFromBytes` in Vyrn. Open: those five rows.
- [ ] S12: `Map<K, V>` as a Vyrn record over arrays, held to parity (decision Q5). Open: `export intrinsic type Map<K, V>` in `std/map.vyrn`, and rows `@has`, `@remove` and `@keys`.
- [ ] S13: `Box<T>`, streams and tasks over the primitives. Open: rows `fromArray`, `fromStep`, `boxStream` and `pullAt`, and the `task$` rows.
- [ ] S14: G6 `exchange`, G8 extern buffers, the allocator proved over typed blocks (decision Q3), and `addr` and `adopt` deleted. Open: both are `intrinsic` in `std/mem.vyrn`. Until S14 lands, the allocator is the one stated postulate.

## Functions attach to their types (`docs/design/types-ns.md`)

The rule landed: `T.f` and the receiver fallback through `prelude::TYPE_HOMES`, `TypeLacksFunction`, `DeclaredByBothLinked`, one std module per scalar, `print` from `std/io`, and `panic`, `assert` and `assertEq` from `std/assert`.

- [ ] `Map`, `Option`, `Result`, `Stream` and `Task` are imported like any other type, and the slice that moves them counts and rewrites their call sites (decided 2026-11-27). Open: `docs/decisions.md` keeps "ambient use stays legal" for `Option` and `Result`, and `vyrn check` accepts a file that names `Option`, `Result` and `Map` with no import.
- [ ] `readLine`, `writeStdout` and `args` move to `std/io` and `std/process` (Q5). Open: the S3 item above.

## Proofs are ordinary code (`docs/design/proofs-r.md`)

Slices 1 to 6, 8 and 11 landed, and so did question 7's clause on a part of a part: `std/proof.vyrn` is gone, `vyrn why --proofs` and `--uses` exist, loops state invariants and measures, a result clause reads `old(e)`, and the proof glyph has a hover. The stage 3 theorems of `docs/proofs.md` reversed this design's rule of no `prove` block; `docs/proofs.md` holds that item.

- [ ] Slice 7: `counter_loop` deleted, and a counter loop judged by an inferred measure (recommendation 10a). Open: `elide::counter_loop` exists, and the kernel line of `docs/decisions.md` reads it.
- [ ] Slice 9: measured recursion, `decreases(m)` on a function. `docs/design/proofs.md` needs it too, for a logic definition that recurses on no enum. Open: `vyrn check` refuses `fn down(n: Int64 where value >= 0) -> Int64 where decreases(n)` with the result clause sentence, and `docs/language.md` says "A recursive lemma runs: no measure shows that its recursion ends".
- [ ] Slice 10: `/`, `%`, masks and shifts by a literal in a clause. Open: `vyrn check` refuses `fn lo(n: Int64 where value % 2 == 0)`, and the sentence allows only "sums and literal multiples".
- [ ] Slice 12: a quantifier in a type's rule, with its own design first. Open: rule `BoundedForm` in `compiler/vyrn-frontend/src/rules.rs` admits a quantifier only in a loop invariant or a result clause.
