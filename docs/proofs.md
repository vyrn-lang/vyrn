# The proof plan

A Vyrn proof is as strong as a Lean 4 proof: the logic is Lean 4's type theory, a kernel in `vyrn-logic` re-checks every proof, and an independent checker re-checks the exports. This file is the plan's checklist. The design it comes from is dated 2026-12-11; its argument, benchmarks and sources are in `docs/design/proofs.md`.

An item is checked only with the pull request that did it and the file or command that shows it met. An open item names what shows it open. A merged pull request's title is no evidence (AGENTS.md, How a track runs). Each item was checked against main at 3d47f35 on 2026-12-17.

## Decisions taken

- The foundation is Lean 4's type theory, with the export gate as the proof of parity (design decision 1).
- Dependent types stay in the logic: theorems, logic-only functions and value types. Run-time code gains none beyond value types (design decision 2).
- End state: every `where` clause is proved or refused in every module, the `proved` key is deleted, and a run-time check is spelled only by a constructor, `T(x)` or `T?(x)`. Until then an unproved clause outside `proved` stays a check (design decision 3).
- Stage 5 (2026-12-15): `fact_flow` may stay as untrusted search whose facts `factcert` kernel-checks, on one condition: no rule in the search names one function or word. A user's predicate with the same theorems gets the same facts.
- Stage 7 (2026-12-14): the model is widened to every type, one type per track, before stage 7's whole-body proofs.

## Stage 1: logic kernel

- [x] Crate `vyrn-logic`: `Env::add`, inductive families, `Quot`, `Nat` literals, a reader of Lean's export format. #433 (`compiler/vyrn-logic/src/`).
- [x] Lean's `Init`, exported by `leanexport`, is accepted whole. #433 (`compiler/vyrn-logic/tests/export.rs`, `init_rechecks`, ignored suite).
- [x] A refusal corpus with an ill-typed term or declaration for each of the 18 `KernelError` variants (`compiler/vyrn-logic/tests/kernel.rs`).

## Stage 2: the model

- [x] `model.rs`, and the model gate: each function the model reads, evaluated in the kernel, equals its wasm run. #438 (`compiler/vyrn-cli/tests/all/modelgate.rs`).
- [x] `Cert.check` and `check_sound`, reflected, so a proved row's proof is `check_sound c g rfl`. #438 (since 2026-12-24 `theorem followsOf` in `std/arith.vyrn`).
- [x] `facts::Cert::verify` is a kernel check. #474 (stage 7 step 1, every row).
- [x] The model of a body and the proof of its verifier written in Vyrn: `std/bodymodel.vyrn` (`outcomeOf`, `wp`, theorem `runs`), 2026-12-24. `Logic.lean` is deleted. The linear certificate and its check are std/arith's `Cert` and `check`.

## Stage 3: theorems

- [x] Grammar: `theorem`, `proof` and tactic blocks; the elaborator with metavariables and first-order matching. #438, #444, #446 (`docs/compiler.md`, the elaborator).
- [x] Tactics `intro exact apply rw simp induction cases omega decide`. #438, #444, #446 (`compiler/vyrn-frontend/src/lexer/grammar.rs`; refusals r226 to r230).
- [x] The logic fragment of pure functions, and the refusal of a logic-only value in a run-time body. #438 (`rules.rs`: "exists only in proofs, and a run-time body cannot hold one").
- [x] B1, logic form: `oddSum(n) == n * n`. #438 (`examples/oddsum.vyrn`, `b1.rs`).
- [x] B2: `reverse(reverse(xs)) == xs`. #444 (`examples/reverse.vyrn`).
- [x] `Nat`, `Int` and `List` in std/logic, written in Vyrn, and the Lean they replace deleted, 2026-12-24 (`compiler/vyrn-logic/tests/ratchet.rs`, `the_logic_holds_no_lean`).
- [x] The rule of 2026-11-25 lifted, and the decision that refinements stop short of full dependent types rewritten, 2026-12-24 (`docs/decisions.md`: "This lifts the rule of 2026-11-25"; "Full dependent types exist in the logic alone").
- [x] The decision that std/logic is Lean source "until stage 3 gives Vyrn theorem syntax" retired, 2026-12-24 (`docs/decisions.md`). Nothing of Lean's `Init` is read: std/logic declares equality and the connectives.

## Stage 4: programs

- [x] `vcgen` over the core, with loop invariants, measures, quantifiers and products in clauses. #448, #458, #460, #463 (`compiler/vyrn-lower/src/vcgen.rs`).
- [x] Tactics `ring` and `bounds`. #458 (`compiler/vyrn-lower/src/theorem.rs`, `Tactic::Ring`, `Tactic::Bounds`).
- [ ] Tactics `calc` and `auto`. Open: neither name appears in `compiler/` (`git grep -n '"auto"\|calc' compiler`).
- [x] A product of two values in a clause, where a `proof` block proves it. #458 (rule `ClauseProduct`).
- [x] `docs/language.md` quotes the refusal's own sentence, 2026-12-24 (rule `ClauseProduct`; its Refinement types section).
- [x] Value-type constructors `T(x)` and `T?(x)`. #475 (`docs/language.md`, `Index<xs>?(i)`).
- [x] `countbad.vyrn` refused. #448 (`compiler/vyrn-cli/tests/proved/core/countbad.vyrn`).
- [x] B1, loop form. #458 (`examples/sumoddloop.vyrn`).
- [ ] B4: binary search returns an index holding the target, or none exists. Open: `examples/search.vyrn` (#460) proves that the index it returns holds the target, not that none exists where it returns `None`.
- [x] B5: `maxOf` over an array, with its loop invariant. #460 (`examples/maxof.vyrn`).
- [ ] B6: a generic call's result carries its instance's clause (`stamp(redact(users), 7)`). Open: no root in `examples/` or the CLI tests holds the program (`git grep -n 'stamp(redact'`).
- [ ] Houdini's facts become checked candidates. Open: `vcgen.rs` uses Houdini for its own candidates; the walk's facts in `elide.rs` are not candidates the kernel checks.

## Stage 5: facts as theorems

- [x] `sorted` and `strict` stated by theorems in `std/order`, read by shape; no fact rule names a function or word. #482 (`compiler/vyrn-lower/src/laws.rs`; `Vyrn.Seq` defines no `Sorted`).
- [x] `std/option`'s clause intrinsics gone: clauses state array windows and variants by shape, for any case of any union. #482, #483, #484.
- [x] `Map.get` over `Key<m>`. #441 (`std/map.vyrn`, `examples/mapkeys.vyrn`).
- [x] `factcert` kernel-checks each fact the walk derives. #476, #481, #482.
- [ ] B3: insertion sort over an array, in place with a `modify` parameter, returns a sorted permutation. Open: `examples/isort.vyrn` (#476) proves it over `List<Nat>` in the logic, not over the array program.
- [ ] `perm` as a definition. Open: no `perm` in `std/` (`git grep -nwi perm std`).
- [ ] The `Map` model in std/logic as a list of distinct keys, and the `sameKeys` clause on `Map`'s `Mappable` impl. Open: no `sameKeys` in `std/`; `std/logic.vyrn` declares no `Map`.
- [ ] `postulates.tsv` shrinks as std/logic gives builtins definitions. Open: 7 rows (`compiler/vyrn-cli/tests/pins/postulates.tsv`); no target set.
- [ ] B7: a key proven present in a map, read without `Option`. Open: needs a check against `examples/mapkeys.vyrn`.

## Stage 6: editor

- [x] `vyrn/goals` and the goal panel. #453 (`compiler/vyrn-lsp/src/main.rs`, `handle_goals`).
- [x] `vyrn why --goals` and `--axioms`. #453 (`compiler/vyrn-cli/src/main.rs`).

## Stage 7: elision through the logic

- [x] Every proved check row carries a kernel-checked term. #474.
- [x] The proof model reads every type. #479, #480, #486.
- [x] Whole-body proofs: `vyrn why --cost` names a body whose removed checks the kernel proves. #486, #487, #488 (613 of 946 bodies the model reads; 934 of 2,292 removed rows).
- [x] The walk is search only, and `elide.rs` and `facts.rs` leave the trusted base: a build leaves out a check only where the logic kernel proves the body without it (`World::keep_unproved`; `modelgate` `a_check_removed_without_a_proof_is_kept` marks a check removed by hand and finds it kept).
- [ ] `verdict::trap_free` is a theorem. Open: `trapFree` in `std/bodymodel.vyrn` states it of one body's checks; the verdict's walk over panics and callees is Rust.

## Stage 8: export gate

- [x] Every theorem of std and of the proving roots written in Lean's export format, re-checked in CI by `nanoda_bin`. #472 (`scripts/ci/lean.sh`, `compiler/vyrn-cli/tests/pins/lean-export.tsv`).

## Erasure

- [x] Theorems, `proof` blocks and logic-only values emit no wasm. #438 (`VYRN_WASM_MANIFEST=check`, the logic function rule in `docs/decisions.md`).
- [x] Each example with a theorem or a `proof` block emits the module it emits with them blank (`compiler/vyrn-cli/tests/all/wasmhash.rs`, `theorems_and_proofs_emit_no_wasm`). 13 of the 16 do. The other 3 rest on their proof: without it `search.vyrn` keeps a check, and a clause of `snocsorted.vyrn` and of `sumoddloop.vyrn` is refused.

## End state

- [ ] Every clause proved or refused in every module, and the `proved` key deleted. Open: `compiler/vyrn-frontend/src/manifest.rs` reads `proved`.
