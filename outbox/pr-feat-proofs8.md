kind: pr
head: feat-proofs8
base: main
title: proofs stage 8: CI re-checks every theorem with Lean's own checker

`vyrn emit-lean` writes a root's theorems in Lean's export format, and a new CI job re-checks every theorem-bearing root and the std/logic exports with `nanoda_bin`, the checker Lean 4.36.0 ships, which shares no code with vyrn-logic.

## What changed

- `481c608` feat(cli): `vyrn emit-lean` writes a root's theorems in Lean's NDJSON export format (vyrn-logic `export.rs` 633 to 1026 lines, `theorem.rs` +25, `main.rs` +32).
- `9f71ef2` test(cli): the ignored test `leanexport` exports every theorem-bearing root and holds its counts to `tests/pins/lean-export.tsv`. A refused root may sit only in the refusal corpus.
- `ba88acc` ci: the `lean` job (`scripts/ci/lean.sh`, in the gate's needs) re-checks each exported root and the four std/logic exports with `nanoda_bin`, under the three axioms the kernel admits. Lean 4.36.0 joins toolpin's table and is pinned by version and sha256 in `compiler/vyrn-logic/logic/vyrn.json` and `vyrn.lock`, apart from the root manifest, so bench, route and pins do not fetch its 600 MB archive.
- `a858f09` re-pins `declarations.tsv`, because emit-lean reads `program.theorems`.
- Catch-up: main merged in (`937b4d4`). Then `aedb5ea` moves `leanexport` under `tests/all` to match #468's single test binary: the ignored-suite filters name `leanexport::` under `binary(all)`, and lean.sh runs `--test all -- --ignored leanexport::`.

## Numbers

| | before | after |
|---|---|---|
| theorem-bearing roots re-checked by Lean | 0 | 5 (18 theorems, 6,267 constants) |
| std/logic constants re-checked by Lean | 0 | 8,381 |
| constants nanoda_bin rejected | | 0 |
| `lean` job time | | 3.0 to 3.9 min, toolchain download included |
| lines | | +701 / -16 before the catch-up |
| refusals lost / gained | 0 / 0 | |

No compiler output moves: the wasm manifest, the corpus diff, check-allocs and the judgments are unchanged.

## Gates

- [x] `cargo fmt --all --check`
- [x] `cargo build --release -p vyrn-cli`, 0 warnings
- [x] `cargo nextest run --release --workspace`: 2029 of 2035 pass locally after the catch-up; the other 6 need wasm2c, which this machine lacks, and pass in CI
- [x] ignored suites with `VYRN_WASM_MANIFEST=check`: the 25 the filter names pass locally, with every pin unchanged
- [x] corpus diff against main, empty (dispatch run 49223032880)
- [x] `init_rechecks` green locally (vyrn-logic changed)
