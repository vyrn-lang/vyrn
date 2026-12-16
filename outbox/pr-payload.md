kind: pr
head: feat-payload-facts-any-enum
base: main
title: Integer payload clauses and match-arm binders read any variant of any enum

An integer clause over a variant's payload is proved for any variant of any enum, and a match arm's binders hold the facts their variant holds.

## What changed

- BREAKING CHANGE: a payload read names its variant and position (`@some(value, C, i)`, operand part `@some:C:i`); elide keeps one slot per variant, position and integer record field, and a return of another variant holds the comparison. ctor erases value types in every variant of any enum result. PayloadUnshown speaks of "a variant" and quotes `return`.
- A match arm's binders hold their variant's facts: `Span(lo, hi) => need(hi)` shows `need`'s clause.
- Payload slots borrow named enums and read only the variant a row names, so the per-row cost no longer grows with the number of variants (compiler_scaling tripwire).
- New witnesses: tests/proved/core/spanwidth and spanwidthbad, an_arm_binder_holds_what_its_variant_holds and an_arm_binder_fact_holds_of_the_binder_alone.

## Numbers

| | before | after |
|---|---|---|
| lines | | +548 / -201 over 14 files |
| refusals lost / gained | | none / none |
| corpus | | r366 sentence moves (trailer), 4 new roots |
| allocs (281 roots vs a8a1342) | | within +0.075% |

## Gates

- [x] `cargo fmt --all --check`
- [x] `cargo build --release -p vyrn-cli`, 0 warnings
- [x] `cargo nextest run --release --workspace` (2049/2049)
- [x] ignored suites with `VYRN_WASM_MANIFEST=check`
- [x] corpus diff against main, empty or explained
