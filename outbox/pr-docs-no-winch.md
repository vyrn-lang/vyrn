kind: pr
head: docs-no-winch
base: main
title: docs: record that wasmtime keeps Cranelift for the dev loop

Records in docs/decisions.md that `vyrn run` and `vyrn test` keep Cranelift, because Winch translates faster but runs slower and the saving is at most 10 ms.

## What changed

- One line in docs/decisions.md: no Winch for `vyrn run` or `vyrn test`, with the measurement and the condition to reopen. No code changes; the winch feature and its switch were measured and not kept.

## Numbers

| | Cranelift | Winch |
|---|---|---|
| translate a module | 2.4 to 14.7 ms | 2.0 to 4.8 ms |
| run time | 1x | 1.0 to 4.1x slower |
| mandelbrot run | 2.0 ms | 7.0 ms |
| lines | | +1 (docs only) |
| refusals lost / gained | 0 / 0 | |

Benchmarks Game programs and jsondecode at their committed inputs, wasmtime 51, release build without incremental, ten rounds interleaving every program and both engines, best of 10, noise band 2 to 18%.

## Gates

- [x] `cargo fmt --all --check` (no code change)
- [x] `cargo build --release -p vyrn-cli`, 0 warnings (no code change)
- [ ] `cargo nextest run --release --workspace` (CI; a Markdown-only change may skip it)
- [x] ignored suites with `VYRN_WASM_MANIFEST=check` (no compiler change)
- [x] corpus diff against main, empty (docs only)
