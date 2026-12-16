kind: pr
number: 482
head: feat-facts-from-theorems
base: main
title: The fact walk reads std's order laws by shape and names no function or word

The fact search names no predicate, order or function: it finds facts from the laws std/order proves, so a program's own predicate or order combinator with the same laws gets the same facts, and factcert kernel-checks each walk step.

## What changed

- Order predicates are found by signature (one `Order`-bound type parameter, one array, a `Bool`); std/order states and proves ten laws for `sorted` and `strict` (small, push, pop, adjacent, implies), and `vyrn-lower/src/laws.rs` reads five law shapes from any program's proved functions.
- factcert kernel-checks each fact the walk derives from the law statements; `Vyrn.Seq` no longer defines `Sorted`/`Strict`, and the decisions.md agreement gap is closed.
- vcgen proves the laws from their bodies: guarded loop invariants, predicates of arrays in invariants, laws called as one guarded fact, fresh-array results; vyrn-prove gains a Farkas/simplex answer for eliminations with no refutation.
- BREAKING CHANGE: std/option's clause-only `payload`, `prefix`, `suffix` and `update` go, with the `ClauseOnlyCall` refusal. Clauses state array windows (`all(k in 0..n, k != i ==> xs[from + k] == ys[k])`) and variants as `value == C(y)`, read by enum shape, so a program's own enum gets the same facts. Other element comparisons are refused as `WindowForm`.
- A std module's proofs run in its own load, not in each importer's.
- Review fixes: a loop candidate its invariant already states is dropped (no repeated premises in goals); a clause naming its own parameter gets ClauseOwn, telling it to write `value` (r372).
- New witnesses and twins: a user order predicate, a user order combinator with and without a refinement law, orders of order parameters, snoc theorems with a swapped comparison or a missing premise, a program's own enum with and without the fact; refusals r370 and r371; example snocsorted.

## Numbers

| | before | after |
|---|---|---|
| lines (.rs/.vyrn/.lean) | | +7,881 / -1,339 over 65 files |
| refusals lost / gained | | ClauseOnlyCall lost; WindowForm, ClauseOwn, r370, r371, r372 gained |
| intrinsic postulates | 112 | 108 |
| allocs | | Allocs-Budget 41%: knucleotide +40.3% (walk and kernel steps on its sort, cut from +174%), fill +11.2%, options +3.4%, other roots under +1.2% |

The builtin flow table regenerates byte for byte. Every moved corpus root is named in a Corpus-Moves trailer.

Follow-ups: variant premises for any enum (per-variant facts and n payloads; today a variant premise is read for two-variant enums with one payload); whole-body vcgen proofs of the walk's steps once the model covers every type; callee needs as vcgen goals; a match arm's binder gets no facts of the variant's value (pre-existing); one profiling slice for the broad +0.3-1% check cost.

## Gates

- [x] `cargo fmt --all --check`
- [x] `cargo build --release -p vyrn-cli`, 0 warnings
- [x] `cargo nextest run --release --workspace`
- [x] ignored suites with `VYRN_WASM_MANIFEST=check`
- [x] corpus diff against main, empty or explained
