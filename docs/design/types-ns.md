# Functions attach to their types

Track ta, design only, on main 261a1c5d4, 2026-11-27. Nothing ran, so no
claim is "tested": each is [verified] (read or grepped), [design] or [guess].
Pointers are under `compiler/vyrn-frontend/src/` unless they say otherwise.

## 0. The answer

1. `T.f(..)` is `f` exported by `home(T)`, a namespace call. `x.f(..)` falls
   back to `home(type(x)).f` only where today's resolution finds no function
   that takes `x`, so no accepted program changes meaning [design].
2. The hard part: the loader decides scope, the checker knows types. The
   loader marks a dot call its scope lacks (`CallForm::Home`); the checker
   resolves it by the receiver's type key and writes the linked callee into
   the call, so every later pass sees an ordinary call [design].
3. Two linked modules exporting one name are refused today even when no
   module imports both (`loader::clash_diagnostics`; backlog item 5)
   [verified]. Slice 0 renames them apart, because a home links on a mention.
4. Stage 1 moves four rows (`@charCount`, `parse`, `lineAt`, `colAt`): 12
   call sites change to `Int64.parse(s)`, 3 files gain an import [verified
   count]. `readFile` becomes `File.read` with the I/O rows (S3), because its
   effect lives on its row until then.
5. A call that resolves today costs nothing new; a home call costs one
   `type_key` String and one lookup in a lazily built index [guess].

## 1. The rule

### What a type brings [design]

- `home(T)`: for a declared type, its `TypeDecl::module` (`ast.rs`, set by
  the loader) [verified field]. For a primitive or built-in constructor, a row
  of one table, `prelude::HOMES` (section 2). One home per type; a module
  may home several types (`std/task` homes `Task` and `Both`) [verified
  `std/task.vyrn`].
- `T.f(args)` reaches every export of `home(T)`, as `ns.f(args)` reaches every
  export of `ns`. That includes a function with no parameter of type `T`,
  such as `parse(s: String) -> Option<Int64>` in Int64's home, and the marker
  type `File` (section 2). It is a namespace, so `Both.sleep(time)` is
  accepted too. Q1 weighs a stricter rule.
- `x.f(args)` reaches an export `f` of `home(type(x))` whose first
  parameter's type key equals `x`'s. A function whose first parameter is
  another type is the checker's argument refusal, as today.
- A generic receiver (`Type::Param`) has no home and dispatches through its
  bounds, so a non-generic std body still dispatches as in its own load, the
  postulate the stored rows rest on (decisions.md) [design].
- A builtin method row (`Builtin::method`, 31 rows) answers for the shapes it
  lists in `Builtin::on`, as if it were a function of each shape's home, until
  its row moves. `s.replace(a, b)` is `@replace` after the parse
  (`parser.rs`, method-form rewrite), and that row lists only `Array`, so a
  `String` receiver falls through to `std/strings` `replace` [verified rewrite
  and `on`; fall-through design]. 31 = 21 literal `.method("..")` rows,
  `at` (`lists`), 5 log levels (`level` closure) and 4 `unary` rows [verified
  by grep and reading `prelude.rs` `table`].

### Resolution order for `x.m(args)` in module M

Stated once, as the checker would apply it in `Checker::call`
(`checker.rs`):

1. A local `m` of `fn` type, called through (today).
2. A protocol method `m`, by today's rule `Checker::calls_method` and
   `Checker::method_call`, where `x`'s type implements the protocol (today).
3. A function `m` in M's flat scope (own or imported) or a builtin row of
   that spelling, where `x` can be its first argument (today, apart from the
   condition).
4. New: `m` exported by `home(type(x))`, first parameter keyed as `x`.
5. Otherwise the refusal today gives: `NotImported`, `NotImportedList` or
   `UnknownFunction` (`rules.rs`), with the same sentence.

Step 3's condition is evaluated only when step 4 has a candidate and the
step-3 candidate fails the argument check. That is a refusal today, so
nothing accepted moves. "Can be its first argument" means the checker's
`coercible` test against the first parameter, with the callee's type
parameters free [design].

A hostile reviewer's cases:

- A module imports `std/stream` `map` and calls `xs.map(f)` on an `Array`.
  Today the call is refused, because `Stream` does not take an `Array`. With
  the rule, step 3 fails and step 4 finds `std/arrays` `map`: a refusal lost.
- A flat `fn first<T>(x: T)` and `home(User)`'s `first(u: User)`: step 3
  admits, so `u.first()` stays the flat one, as today. `User.first(u)` reaches
  the home one.
- `type Port = Int64 where ..` with an imported `f(x: Int64)`, and `home(Port)`
  exporting `f(p: Port)`: step 3 admits by coercion, as today. A rule that
  preferred the home would silently change this call, and that is why the
  home comes last.
- A protocol method and a home function of one name: step 2 wins, as
  today; `T.m(x)` names the function.

There is no new ambiguity refusal. Steps 1-3 decide as today, and step 4 has
at most one candidate, because one module exports a name once.

### `T.f` resolution

The loader resolves `T.f` in the walk that already resolves `ns.f`
(`loader::NsResolver::expr`, the `CallForm::Method` arm with a bare head)
[verified walk]. A head that names a type visible in M (own, imported,
primitive or prelude) and no local or namespace becomes
`resolved_name(foreign_renames, home(T), f)`, through `resolve_member`'s
logic. The receiver argument goes, and the form becomes `Plain`. The parser's
SIMD arm (`F32x4.splat`, `parser.rs`) is this rule hard-coded for three heads;
it is deleted when `std/simd` holds those functions (design-builtins S5)
[verified arm; deletion design].

New refusals, each with one witness:

- `TypeLacksFunction { ty, name, module }`: "`{ty}` has no function `{name}`:
  `{module}` exports none". It covers `Shape.Circle(1)` too, because a
  variant takes no qualifier (docs/language.md "Enums") [design].
- `ns.T.f(x)` today reaches the `ns.Enum.Variant` arm and is refused
  `NamespacedVariant`. With the rule, it is `home(ns.T).f` where `T` is a
  type `ns` exports and `f` is no variant of it [design].

### Docs it amends

- decisions.md "No inherent methods. `x.m(a)` is `m(x, a)`" becomes: "A
  function attaches to its type's home module: `T.f` is `f` of the module
  that declares `T`, and `x.f()` reaches it where no function in scope takes
  `x` (decided 2026-11-27 by the user). No `impl` block declares one, and a
  function has one home."
- docs/language.md "Functions", "Generics and protocols" and, for slice 0,
  "Modules and imports" [verified the sentences exist].

## 2. Where primitives' functions live

### The table [design]

`prelude::HOMES: &[(&str, &str)]`, a type key mapped to a std spec, is the
one home of the fact. A type gets a row when it gets its first function:

| Type key | Home | Holds in stage 1 |
|---|---|---|
| `String` | `std/strings` (exists, 19 exports, 77 importers) | its 19 exports, plus `charCount` |
| `Int64` | `std/types/int64` (new) | `parse` |
| `Array` (also `ArrayN`, `SmallArray`) | `std/arrays` (exists, 8 exports, 25 importers) | its 8 exports |
| `Stream` | `std/stream` (exists, 7 exports) | its 7 exports |
| `Task` | `std/task` (exists) | its exports |

[verified export and importer counts by grep over examples/, std/, site/]

Each scalar needs a module of its own, because `T.f` is `home(T).f`:
`Int64.parse` and `Float64.parse` cannot both be `parse` in `std/numbers`. So
`std/numbers` stays the formatter and parser library, and `std/types/float64` later
holds `parse` over `parseFloat64` [verified `std/numbers.vyrn` exports
`parseInt64`, `parseFloat64`, `parseUInt64`; split design].

`types::type_key` returns `None` for `Float`, `IntN`, `Array`, `Map`,
`Stream`, `Task` and the SIMD types [verified `types.rs` `type_key`]. The rule
needs a key for each. Recommend extending `type_key` itself, one home for the
key. The impls of those types then key too, so the slice witnesses any impl
refusal that moves [design].

### "In scope by default" [design]

- The type names `Int8`..`UInt64`, `Float32`, `Float64`, `Bool`, `String` and
  `Unit` need no import (today too). Q2 recommends the same for `Array`,
  `Map`, `Option`, `Result`, `Stream` and `Task`: 247 of 452 corpus files name
  `Array<`, 88 `Option<`, 53 `Map<` [verified count].
- Their home's functions come with them: `s.trim()` and `Int64.parse(s)` need
  no import. A plain `trim(s)` still needs `import { trim } from
  "std/strings"`. Only the two attached forms reach a home.
- A primitive home links on a mention, as an `RT_MODULES` row does
  (`loader.rs`, "The injected imports"). The mention is a `CallForm::Home`
  call's written name that the home exports, or a `T.` head naming the type.
  Every such call is refused today, so on today's corpus no program links a
  module it did not link before [verified mechanism; consequence design].
- A home linked on a mention is not prefixed: a prefix renames its functions
  in the wasm name section (`vyrn-codegen/src/wasm.rs`) and moves 77 roots'
  manifest rows for no fact [verified name section]. Slice 0 renames apart
  only on a real clash.

### The 128 rows in stage 1

Stage 1 is design-builtins S1, the four rows that already run a Vyrn body
through `Builtin::route` [verified `prelude.rs` `.route("text$charCountV")`,
`"text$lineAtV"`, `"text$colAtV"`, `"runtime$parseV"`]:

| Row | Becomes | Spelling | Sites that change |
|---|---|---|---|
| `@charCount` | `std/strings` `charCount`, body of `std/text` `charCountV` | `s.charCount()`, unchanged | 0 of 6 [verified: bytecount, copy, jsondepth, site/guide/text, std/numbers and std/von tests; `examples/encoding.vyrn` declares its own `charCount`] |
| `parse` | `std/types/int64` `parse`, body of `std/runtime` `parseV` | `Int64.parse(s)` | 12 calls in 10 files, one in a `std/cli` quote; the 13th match is a test name in `std/json/reader` [verified] |
| `lineAt`, `colAt` | `std/text` `lineAt`, `colAt` under their own names | unchanged, plus an import | 0 calls; `examples/textbytes.vyrn`, `std/vyx.vyrn` and `std/vyx/hints.vyrn` gain an import [verified] |

`lineAt` takes `Array<UInt8>`; byte text does not belong in `std/arrays`, so
it stays a plain import [design].

The next three rows go with design-builtins S2, after the caller-site stamp
(G9): `assert` and `assertEq` become default free functions with the same
spelling; `@str` becomes `toString` in each scalar's home, still spelled
`n.toString()` (385 method sites, 0 change) [verified count; staging design].

Rows with no type:

| Rows | Spelling | Sites |
|---|---|---|
| `print`, `panic`, `assert`, `assertEq` | unchanged, default free functions of one `std/core` module | 1,716, 142, 943, 1,830 [verified count] |

Q4 asks whether to keep them so.

The I/O rows go with design-builtins S3, because each row carries its effect
atom (`Builtin::effect`, `FsRead` on `readFile`) and no declaration can carry
one until then [verified `prelude.rs` `readFile` row]. Proposed spellings,
with today's call counts (calls, files) [verified count, spelling design]:

| Today | Then | Calls, files |
|---|---|---|
| `readFile(p)` | `File.read(p)` | 40, 29 |
| `readFileBytes(p)` | `File.readBytes(p)` | 1, 1 |
| `writeFile`, `writeFileBytes` | `File.write`, `File.writeBytes` | 3, 3 |
| `renameFile`, `fsyncFile` | `File.rename`, `File.sync` | 3, 2 |
| `listDir`, `listDirKinds` | `File.list`, `File.listKinds` | 16, 13 |
| `readLine`, `writeStdout`, `args` | Q5 | 7, 5, 8 |

`File` is `export type File = Never` in a new `std/files`. `Never` marker types
exist already: `std/sorting` `Asc<T> = Never` [verified `std/sorting.vyrn` 8].
A value of `File` cannot exist, so `File` is a namespace and nothing else.
`import { File } from "std/files"` brings `File.read`.

## 3. Generic types

- The home is keyed on the type constructor, as an impl is (decisions.md
  "Generic impls are keyed on the type constructor") [verified text]: `Array<T>` in
  `std/arrays`, `Stream<T>` in `std/stream`, `Task<T>` in `std/task`;
  `Map<K, V>` in a new `std/map` when `@has`, `@remove` and `@keys` move
  (design-builtins S12); `Option<T>` and `Result<T, E>` in new `std/option`
  and `std/result` when either gets its first function [design].
- A function on one instance stays in the constructor's home if it is about
  the container: `std/arrays` `includes(xs: Array<String>, ..)` is
  `names.includes(n)`. `std/types/float64-sum` `sum(xs: Array<Float64>)` is not homed, so it
  stays a plain import [verified exports; placement design].
- `ArrayN` and `SmallArray` map to `Array`'s home, as the builtin rows list
  `lists = [Array, ArrayN, SmallArray]` [verified `prelude.rs`]. The first
  parameter's key test admits them by coercion where the checker does [guess:
  coercion from `SmallArray` to `Array` not checked].
- `T.f` takes the bare constructor: `Array.map(xs, f)`. "Method form takes no
  explicit type arguments" (`parser.rs`) holds [verified comment]. `Array` is
  a contextual word that lexes as an identifier
  (`lexer/grammar.rs` `CONTEXTUAL`), so `Array.map(..)` parses as `F32x4.splat`
  does [verified for `F32x4`; guess for `Array` in expression position].

## 4. What breaks

Counts are over `examples/`, `std/` and `site/`, 452 `.vyrn` files [verified
grep].

| Change | Calls | Files | Kind |
|---|---|---|---|
| `parse(s)` to `Int64.parse(s)` | 12 | 10 | BREAKING: `parse` is unknown without the qualifier |
| `lineAt`, `colAt` need `import { .. } from "std/text"` | 0 | 3 | BREAKING |
| `s.charCount()` | 0 | 0 | none |
| `fn parse`, `fn charCount`, `fn lineAt` and `fn colAt` in user code | - | - | refusal lost: no longer reserved (`checker::RESERVED`, `prelude::tests::every_seeded_name_is_reserved_or_unspellable`) |
| unimported `x.f()` on a type whose home exports `f` | 0 | 0 | refusal lost (`NotImported`), one witness |
| two linked modules export one name, no module sees both | 0 | 0 | refusal lost (`DeclaredByBothLinked`), one witness |
| S3 later: `readFile` and the I/O rows | 70 | about 45 | BREAKING, with its slice |

The compiler holds 1,152 more `.vyrn` files; the refusal corpus and the
diagnostics pin show which move [verified count].

No migration. The user dropped compatibility hints on 2026-10-01
(decisions.md "Compatibility hints for removed spellings were dropped"), and
the slice rewrites the 12 sites itself [verified text]. A `vyrn fix` rewrite
(`migrate.rs`) is worth its lines only for the I/O rows in S3, and even there
70 sites are fewer than one rewrite costs to write and delete [guess].

## 5. Editor

All in `symbols.rs` [verified function names; extensions design]:

- `member_completions` after `x.` offers builtin rows, fields and impl
  methods today, but no user function, although `x.f()` calls one. Add each
  export of `home(ty)` whose first parameter's key is the receiver's. Today's
  flat-scope functions with such a first parameter are added too, so
  completion shows what step 3 and step 4 accept.
- After `T.`, where `T` is a type name and no local: the exports of
  `home(T)`, built the way `analysis.namespaces` members are for `ns.`. For a
  primitive, the editor reads the home's interface even when no mention linked
  it, because completion runs before the name is written. One interface read
  per primitive home per analysis, cached by the session [guess: the judgment
  memo caches per root, not checked].
- Hover and Ctrl+Click: `resolve` finds a member's declaration with
  `s.kind == SymbolKind::Method`. A home function is a `Function`, so the
  lookup takes (module, written name) and jumps into its file. A moved row
  then jumps into `std/strings.vyrn` instead of the prelude document
  (`prelude_document`, `Resolution::builtin`) [verified both paths].
- The checker's name rewrite (section 6) gives the analysis one resolved
  callee per call, so `references` finds a home call by its linked name.

## 6. Cost

### Per load [design, cost guess]

- `NsResolver`: one `HashSet` lookup per bare-head dot call, beside today's
  namespace lookup; a `T.f` allocates one `String`, as `ns.f` does
  (`resolve_member`) [verified].
- The visibility pass (`check_name` in the link) marks a dot call whose name
  is out of scope instead of refusing it. The mark is an in-place change of
  `CallForm`, with no allocation. The pass that knows scope and the walk that
  rewrites the AST are separate today, so the scan records the call's
  `NodeId` for the walk [guess: the ref scan records names and lines, not
  ids].
- `drop_unreached` keeps a lazy function whose written name a marked call
  spells, whatever its linked name. It reads `Spellings::written` per lazy
  function on a marked name, and nothing otherwise [verified that roots are
  linked names; design].

### Per call in the checker [design]

- A call that resolves today: no new work.
- A marked call: the receiver is typed once, as `method_call` types it, then
  one `type_key` (one `String`), one lookup in the home index, and
  `check_declared_call` as any call.
- A step-3 candidate that fails while a step-4 candidate exists: the
  argument check runs twice. That path is a refusal today.
- The home index, `(module key, written name) -> linked name`, derives from
  `program.functions` and `Spellings::decls`, no new table, built in a
  `OnceCell` on the first marked call: 120 to 395 std entries (decisions.md)
  plus the user's, about one node allocation per 11 [guess].
- After the check the driver writes each marked call's linked callee into
  its `name`; `form` stays `Method`, so a refusal still numbers arguments
  after the receiver (#577), and the core's `by_receiver`
  (`vyrn-lower/src/core.rs`) sees a name no protocol declares [verified
  `by_receiver`; rewrite design].

### The measurement that licenses it

- Slices 0 and 1: `check-allocs.sh` equal within 8 allocations per root (no
  root makes a marked call); `compiler_scaling`, no new `KNOWN`;
  `check-speed.sh`, no incremental.
- Slice 2 moves allocations in the roots that call the four rows: 6 for
  `charCount` link `std/strings` where `std/text` was always linked, and 10
  link `std/types/int64`. If a root grows more than 0.1 percent, the commit states
  `Allocs-Budget: N%` with the rows it deletes beside it. `fuel` holds; the
  bodies are the same, so a fuel move is a defect [design].

## 7. Slices

0. `fix(frontend)`: two linked modules may export one name. `rename_apart`
   renames the later module's declaration (sorted, as today); a module that
   sees both flat keeps `DeclaredByBothLinked` and its namespace fix. Licence:
   corpus diff equal byte for byte; one witness of the lost refusal under both
   binaries (`std/arrays` and `std/stream` imported by two modules); the
   diagnostics pin; `VYRN_WASM_MANIFEST=check` green, because an accepted
   program had no clash to rename. Closes backlog item 5 [design].
1. `feat(frontend)`: the rule. `CallForm::Home`; `T.f` in `NsResolver`; the
   home index; steps 3 to 5 in `Checker::call`; the post-check rename;
   `type_key` total; `prelude::HOMES` with `String`, `Array`, `Stream` and
   `Task`; `TypeLacksFunction`; the editor of section 5; docs/language.md and
   the decisions.md amendment. Licence: refusal corpus, with lost witnesses
   (`NotImported` on a homed dot call, a non-admitting flat candidate) and the
   gained `TypeLacksFunction`; corpus diff equal; `given` green; LSP suite;
   `check-allocs` equal; lines before and after `checker.rs`, `loader.rs` and
   `symbols.rs` per their census (`tests/frontend_census.rs` names
   `fn member_completions`) [verified census section].
2. `refactor(frontend)`: design-builtins S1 under this rule. Deletes 4 rows,
   their `route`s and the `V` twins' names; adds `std/types/int64` and `charCount`
   in `std/strings`; rewrites the 12 `parse` sites and the 3 imports.
   `BREAKING CHANGE:` for `parse` and for `lineAt` and `colAt`. Licence:
   corpus diff, where each moved byte is a rewritten site; manifest `write`
   with every moved row explained from `wasm2wat` (names only:
   `text$charCountV` to `charCount`); refusal corpus (the reserved-name refusal
   lost for `fn parse`, with its witness); `fuel` equal; `check-allocs`
   with a budget if needed; site tests (`site/guide/text.vyrn`).
3. Design-builtins S2 (`assert`, `assertEq`, `@str`) and S3 (I/O rows,
   `std/files`, `File.read`), each spelled by this rule. Their licences are in
   design-builtins.md section 6.

Lines, a guess: slice 0 about +40 -30; slice 1 about +250, deleting no rule,
so its body says why; slice 2 about +20 -60.

## 8. Open questions, each with a recommendation

- Q1. Does `T.f` reach every export of `home(T)`, or only functions that
  name `T` in a parameter or the result? Recommend every export. It is one
  rule, the namespace rule, and `File.read(path)` names `File` nowhere. The
  cost is that `Both.sleep(time)` is accepted beside `Task.sleep(time)`.
- Q2. Are `Array`, `Map`, `Option`, `Result`, `Stream` and `Task` in scope
  by default like the scalars? Recommend yes: they are language types with
  literal syntax and seeded rows, and an import would touch 247 files for
  `Array` alone.
- Q3. Do the `prelude.vyrn` types (`Request`, `Validation`, the reflection
  records) stay injected? Recommend yes until their builtins move.
- Q4. Do `print`, `panic`, `assert` and `assertEq` stay default free
  functions? Recommend yes, declared in one `std/core` whose exports are in
  every module's flat scope and still reserved. They take any type, or none,
  and 4,631 sites spell them. A `Stdout.print(x)` buys nothing a reader needs.
- Q5. `readLine`, `writeStdout` and `args`: `Stdin.readLine()`,
  `Stdout.write(b)` and `Process.args()` in `std/io` and `std/process`, as
  `Never` marker types like `File`? Recommend yes, decided with S3, since 20
  sites change.
- Q6. A primitive's home: `std/types/int64`, or `std/core/int64`? Recommend flat
  files, made with a type's first function; no std module sits in a
  subdirectory today [verified listing].
- Q7. Home last, or home before the flat scope? Recommend last. A home before
  the flat scope reorders the `Port` case of section 1 silently. Home last
  turns only refusals into acceptances.
- Q8. Design-builtins Q1: recommend this rule replaces option A. Moved names
  stop being reserved, and the qualifier or receiver carries the home.

## Decisions (user, 2026-11-27)

- Default scope: the scalars and Array need no import. Map, Option, Result, Stream and Task are declared in Vyrn code and imported like any other type; their functions come with them. This reverses the note's Q2 recommendation: count and rewrite the call sites in the slice that moves them.
- print, panic, assert and assertEq are imported, not default (the note's Q4 reversed): they live in a std module the user names in an import.
- Q1: T.f reaches every export of T's home module.
- Q6: one module per scalar (std/types/int64, std/types/float64, ...); String stays std/strings.
- Q3, Q5, Q7, Q8: as recommended.
- USER DECISION 2026-11-28: print, panic, assert and assertEq come from one module, std/core (import { print, assert } from "std/core").
- USER DECISION 2026-11-28 (replaces std/core): print from std/io (readLine and Stdout.write join it in S3); panic, assert, assertEq from std/assert. "core" names no concern.
