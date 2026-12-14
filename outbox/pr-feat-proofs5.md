kind: pr
head: feat-proofs5
base: main
title: proofs stage 5a: the kernel certifies every fact the walk derives

Every fact the fact walk derives at a row, join or loop head is now proved from the facts before it with Vyrn.Seq's theorems, and the logic kernel checks each proof term. A step it cannot prove is refused (FactUnproved). B3, insertion sort returning a sorted permutation, is proved.

## What changed

- `c1a6c9c` Logic.lean: Vyrn.Seq theorems for sorted, strict and the lexicographic orders, and the push and pop rules.
- `c0bb46a` `image::statements`: seq.image keeps each theorem as its statement alone (637 KB to 57 KB).
- `3dc7970` factcert: each fact the walk derives is certified and kernel-checked, and FactUnproved refuses an unproved step. It caught a real walk bug: a chain through the last element of an array that may be empty proved nothing (fixed by `State::full`). Pins grow by hand: List, Nat, Eq and Option name logic constants.
- `2d90014` B3: `examples/isort.vyrn` proves insertion sort returns a sorted permutation of its input. Both wrong twins (one drops an element, one swaps the comparison) are refused at their goals.
- `3e1183c` docs in order.rs.
- Catch-up: main merged in (`19a97fa`), clean.

Not in this slice: the walk stays as the search, so order.rs's word recognition and fact_flow.rs remain. Their deletion and all of 5b (option intrinsics, the Map model, removing fact_flow) come next. Private functions' summaries are not certified yet.

## Numbers

| | before | after |
|---|---|---|
| lines: fact_flow.rs / factcert.rs / order.rs | 2,329 / 0 / 407 | 2,518 / 1,899 / 408 |
| lines: Logic.lean / std/logic.vyrn | 2,870 / 66 | 3,243 / 66 |
| seq.image | 637 KB | 57 KB |
| allocations, knucleotide (66 kernel checks of its sort) | | +130% (`Allocs-Budget: 131%` in 3dc7970); every other root unmoved |
| refusals lost / gained | 0 / 0 | refusal corpus 1,869 roots, 0 bytes moved |

## Gates

- [x] `cargo fmt --all --check`
- [x] `cargo build --release -p vyrn-cli`, 0 warnings
- [x] `cargo nextest run --release --workspace` (2034/2034 on the branch; after the catch-up, all but the 6 tests that need wasm2c pass locally)
- [x] ignored suites with `VYRN_WASM_MANIFEST=check`: 24/24
- [x] corpus diff against main: empty for shared roots; the new roots are B3's three
- [x] vyrn-logic 22/22 with `init_rechecks`
