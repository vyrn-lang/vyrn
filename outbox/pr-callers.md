kind: pr
head: feat-whole-body-callers
base: main
title: Whole-body proofs cover 613 bodies

Two changes widen whole-body proofs: a loop keeps what the loops before it established, and every borrowed array field holds its length.

## What changed

- d8d357d feat(lower): at each loop, whole-body proofs also try the head facts and the exit test of the loops before it, where this loop writes none of their terms; Houdini keeps those that hold (507 -> 511 of 882 bodies). Passing every candidate of an earlier loop instead proves 510 in 8% more time.
- 3ac0cb9 fix(lower): a borrowed array field of any element type holds its length in the field's slot. An `Array<Float64>` column used to read the length of an unbounded phantom array, so a loop over `c.mass` could not keep `i >= 0`. The model now reads 946 of 1,197 corpus bodies with removed rows (from 882).

## Numbers

| | before | after |
|---|---|---|
| lines | | +91 / -18 over 2 files |
| refusals lost / gained | | none / none |
| bodies proved whole | 507 | 613 |
| removed rows proved | 778 of 2,098 | 934 of 2,292 |
| corpus | | empty diff |
| allocs | | within 0.1% |

No pins moved; Logic.lean untouched. The seven ignored corpus suites pass (model agrees with wasm, kernel, fnverdicts, verdicts, whyproofs, given, leanexport).

## Gates

- [x] `cargo fmt --all --check`
- [x] `cargo build --release -p vyrn-cli`, 0 warnings
- [x] `cargo nextest run --release --workspace` (2050/2050)
- [x] ignored suites with `VYRN_WASM_MANIFEST=check`
- [x] corpus diff against main, empty or explained
