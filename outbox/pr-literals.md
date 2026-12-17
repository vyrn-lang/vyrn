kind: pr
head: model-array-literals
base: main
title: Whole-body proofs cover 623 bodies

The proof model reads array literals of words and a builtin's length clause, so 10 more bodies prove whole.

## What changed

- 3e87be3 feat(lower): an array literal of words, with up to 64 elements that are names or constants in `Int64`, is modelled as its elements pushed in order (613 -> 618 bodies).
- 6105f8e feat(lower): a builtin's length clause (`prelude::resizes`, one case for every receiver) holds at a call the model reads as any value, as in `bytes("{")[0]` (618 -> 623 of 948 bodies).

## Numbers

| | before | after |
|---|---|---|
| lines | | +67 / -1 in `model.rs` |
| refusals lost / gained | | none / none |
| bodies proved whole | 613 | 623 of 948 |
| removed rows proved | 934 | 949 of 2,296, none lost |
| corpus | | empty diff |
| allocs | | within 0.1% |

No pins moved; Logic.lean untouched. Ignored suites pass: model agrees with wasm, kernel, fnverdicts, verdicts, whyproofs.

## Gates

- [x] `cargo fmt --all --check`
- [x] `cargo build --release -p vyrn-cli`, 0 warnings
- [x] `cargo nextest run --release --workspace` (2050/2050)
- [x] ignored suites with `VYRN_WASM_MANIFEST=check`
- [x] corpus diff against main, empty or explained
