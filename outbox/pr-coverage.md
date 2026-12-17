kind: pr
head: feat-whole-body-coverage
base: main
title: Whole-body proofs cover 507 of 882 bodies

Two fixes widen the bodies whose removed checks the logic kernel proves whole, from 345 to 507 of 882.

## What changed

- 3653474 fix(lower): a list name's own slot, where the program writes it, keeps the window of a length (0..MAX), so loops over call results and map keys bound their counter (345 -> 486 bodies).
- 882ba8c feat(logic): a branch on `==` or `!=` knows the comparison it took. Lean's cmpF sides become lists of alternatives (F.under/F.prem, Side.same/apart), with soundness proved, and the logic and toy images re-exported (486 -> 507 bodies).

## Numbers

| | before | after |
|---|---|---|
| lines (without exports) | | +171 / -44 over 6 files |
| refusals lost / gained | | none / none |
| bodies proved whole | 345 of 882 | 507 of 882 |
| removed rows proved | 544 of 2,098 | 778 of 2,098 |
| corpus | | empty diff |
| allocs | | 3653474 within 0.1%; 882ba8c Allocs-Budget 1.1% (examples/options.vyrn +1.02%, 11 roots +0.1-0.4%) |

Pins moved: tests/cost knucleotide (ranked, pack and thirdSequence now prove whole). The theorems re-check under Lean's nanoda_bin.

## Gates

- [x] `cargo fmt --all --check`
- [x] `cargo build --release -p vyrn-cli`, 0 warnings
- [x] `cargo nextest run --release --workspace` (2050/2050)
- [x] ignored suites with `VYRN_WASM_MANIFEST=check`
- [x] corpus diff against main, empty or explained
