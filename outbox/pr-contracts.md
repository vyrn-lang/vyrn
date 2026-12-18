kind: pr
head: whole-body-record-invariants
base: main
title: Whole-body proofs read contracts over the call graph

Whole-body proofs infer contracts across calls (record invariants, private functions' entry facts, callee result facts), prove each where it is produced, and name each in `vyrn why --cost` and the editor.

## What changed

- b310c44: a record invariant is proved wherever a record is handed on.
- cb75157: entry facts of private functions, proved at each caller's call. Only a private function all of whose run callers are walked takes them (`World::summaries`).
- 2b133e7: a wrapping write of literals folds to its value.
- 24b24c9: callee result facts proved at each return and never assumed inside the callee's recursion group (`World::groups`).
- 49be9b9: parse pin rows for the new witnesses.
- 0b26dda: the editor infers entry facts of the root file's private functions.
- abadf52: `vyrn why --cost` and the editor's lenses state each inferred contract and its producer, or the caller that breaks it. docs/tooling.md documents it, with the known gap: the editor shows no record-invariant lenses, because it builds only the open file's bodies.

## Numbers

| | before | after |
|---|---|---|
| lines | | +1,948 / -62 over 29 files |
| refusals lost / gained | | none / none |
| bodies proved whole | 623 | 646 of 948 |
| removed checks proved | 949 | 987 of 2,296, none lost |
| corpus | | 3 new roots, no root moved |
| allocs | | within 0.1% |

## Gates

- [x] `cargo fmt --all --check`
- [x] `cargo build --release -p vyrn-cli`, 0 warnings
- [x] `cargo nextest run --release --workspace` (2053/2053; editor e2e 165/165)
- [x] ignored suites with `VYRN_WASM_MANIFEST=check`
- [x] corpus diff against main, empty or explained
