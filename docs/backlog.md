# The backlog

Open defects and features that tracks found and no pull request has closed. An item names the file or the command that shows it open; a witness program is written out where one line holds it. An item leaves this file with the pull request that closes it (AGENTS.md, How a track runs). Work with a design behind it lives in `ROADMAP.md`, and the proof plan in `docs/proofs.md`; neither is restated here.

Each item was checked against main at cbe254f on 2026-12-17, with `vyrn` built from that commit. Where no blocker is named, none is recorded: the item waits only for a track.

## Language

- `for i in a..b`. Open: `for i in 0..10 { }` is refused with "expected LBrace, found `..`".
- Literal arms and or-patterns in `match`. Open: an arm `1 | 2 => 10` is refused with "expected identifier, found `1`", and the arms after it with two more refusals.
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
- One bad `match` arm gives three refusals. Open: `Some(x) => x +,` reports at 3:23, then `=>` at 4:14 and a stray `}` at 6:1.
- A comparison with `None` does not take its type from the other side. Open: `if f() != None`, with `fn f() -> Option<Int64>`, is refused with "cannot infer the type of `None`" at 5:15.
- A refused `if` condition hides the typed refusals of its body. Open: in `if nope() { let y = g("s") }`, with `fn g(x: Int64)`, only `nope` is reported; the same body under `while bad2` reports its argument mismatch.
- `vyrn check` reads a `.vyx` file as Vyrn. Open: `vyrn check x.vyx` on a template prints one "expected `fn` ... at top level" refusal per token (22 for a one-line template).
- A join of two refinement types prints its base. Open: `let x = if b { p } else { a }` with `p: Port`, `a: Age`, then `let y: String = x`, says "initializer is Int64", not `Port | Age`.
- An enum is spelled by its structure in the `==` refusal: "found enum { A, B }", not `E`.

## Prover

- A difference with a lower bound is not exact for `Int64`. Open: `fn f(n: Pos) -> Nat { return Nat(n - 1) }`, with `Pos` `value > 0` and `Nat` `value >= 0`, keeps the check: `vyrn why --cost` says "`n` is a parameter, so the function cannot know what its callers pass". `x - c`, with `c > 0`, is exact where the lower bound shows `x >= MIN + c`; no upper bound is needed. `x + c` is symmetric.

## Lowering

- The core binds a copy for each `&&` of a condition. Open: `vyrn emit-lowered` of `if a > 0 && b > 0 && a < b` writes `let @t5 = @t2` and `let @t7 = @t1`.

## One home

- A place's root is walked four times: `vyrn-lower/src/core.rs` `root_name`, `kernel.rs` `root_of`, `elide.rs` `place_root`, `provenance.rs` `place_root`.
- `std/contract.vyrn` `isTypeParam` states `parser::is_member_type_param` a second time; its comment says it mirrors it.
- `vyrn-frontend/src/migrate.rs` (149 lines) rewrites the leading-bar enum form for `vyrn fix`, and its doc says to delete a rewrite once no maintained source holds its spelling. None does: `git grep -nE '^\s*(export )?type \w+(<[^>]*>)? = \|'` over `*.vyrn`, `*.vyx` and `*.md` finds nothing. Nothing blocks the deletion.
- `VyrnNode.rule` is a `String` (`vyrn-frontend/src/gen.rs`, `Expr::str(n.rule)`), so a misspelt rule name compiles.
- `VyxTemplate` holds `err` beside its nodes (`std/vyx.vyrn`), not a sum of the two.
- `Program.seen` is a public field (`ast::Program`).
- The doc of `arena_route` (`vyrn-codegen/src/direct.rs`) names `Gen::str_alloc`, which the tree does not define.
- Bytes above 0x7F outside the tests: `vyrn-lower/src/factcert.rs` (2 lines) and `vcgen.rs` (1 line), besides `Logic.lean`.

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

- The committed Lean exports in `compiler/vyrn-logic/logic/` are 58.6 MB of NDJSON: `logic.ndjson` 20.9 MB, `toy.ndjson` 20.6 MB, `prove.ndjson` 6.4 MB, `seq.ndjson` 6.1 MB, `cert.ndjson` 4.8 MB (`ls -la`). The compiler embeds the `.image` files. Blocked by CI replaying the images through the kernel instead (estimated 60 to 80 lines in `vyrn_logic::image`, a guess), or by the proof plan's deletion of `Logic.lean` (`docs/proofs.md`).

## Parked

- View values: `t::A` as a value of a view type, and `-> some A`. Open: `let v = t::A` is refused with "`t::A` names the protocol of a method call and is not a value". Blocked by a program that needs one (Max, 2026-11-05).
- The GPU route: the naga probe, a SPIR-V emitter checked by `spirv-val`, the browser through WGSL, a Vulkan host. Open: nothing in the tree names SPIR-V or naga. Blocked by order: last (Max, 2026-11-04).
- The first pre-release, `v0.1.0-alpha.1`. Open: the remote has no tag (`git ls-remote --tags origin`); `docs/releasing.md` names it. Blocked by Max.
