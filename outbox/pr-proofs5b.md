kind: pr
head: feat-proofs5b
base: main
title: proofs stage 5b: options and maps through the logic's definitions

Option's clauses and the Map model become logic definitions and theorems. `Map.get` takes a `Key<self>` and returns `V` with no Option. A function may keep every key of its argument, and the store, remove and keep rules are kernel-checked theorems of the Map model.

## What changed

- `de95178`: Option's extension and truncation clauses read through Vyrn.Seq definitions.
- `537114f`, `3ab17a5`, `b853d0b`: a member's value type may name its receiver (`Key<self>`). `std` `Map.get(k: Key<self>)` returns `V`, with its proof read from the key's membership. docs/api regenerated.
- `9926862`: the `Vyrn.Seq.Map` model in std/logic.
- `b5eeb78`: every-key frames on user functions, and r336 (FrameUnkept) refuses a frame a function does not keep. Corpus-Moves r203 and r204.
- `d39a39b`, `9dd8700`: atSet's and remove's clauses and the key walk's keep rules are kernel-checked theorems of the Map model.
- `3081d10`: Key moves to std/keys.
- `92c428b`: perf. One protocol's built-in impls are parsed alone, with no per-site copies in value erasure.
- `98af6a9`, `cd6acac`, `6a5549d`, `755b9ab`, `fe49d66`: rustfmt, re-pins and main merges. `2c3fbd8` carries `Allocs-Budget: 6.3%`.

Not in this slice: `fact_flow.rs` and order.rs's special cases stay as the walk's untrusted search, which factcert certifies (docs/decisions.md, stage 5 line). The agreement theorems between std/order's bodies and Vyrn.Seq's Sorted, Strict and perm (B6) are the next slice.

## Numbers

| | main | this PR |
|---|---|---|
| postulated clauses | 12 | 10 |
| fact_flow.rs / order.rs | 2,518 / 408 | 2,612 / 408 |
| factcert.rs / Logic.lean | 1,899 / 3,353 | 2,287 / 3,545 |
| std/logic.vyrn | 66 | 66 |
| allocations | | ctorpass +6.2%, ctorprotocols +4.9%, ctorstd +2.9%, stream* about +2.1%, membench +1.7%, site/export 0 (`Allocs-Budget: 6.3%`) |
| refusals lost / gained | 0 / 1 (r336) | r203 and r204 move (Corpus-Moves) |

A program that loads std/map now also loads std/keys and erases Map.get's value site. That cost was +19.2% before 92c428b.

## Gates

- [x] `cargo fmt --all --check`
- [x] `cargo build --release -p vyrn-cli`, 0 warnings
- [x] `cargo nextest run --release --workspace` (CI run 49554200732)
- [x] ignored suites with `VYRN_WASM_MANIFEST=check`: all pass except elide's 3 GiB test, which the cloud cannot run
- [x] corpus diff against main: r203 and r204, named in Corpus-Moves
