kind: pr
head: feat-profiler
base: main
title: feat(profile): measure a run per call path, sample its time, and query it with `vyrn profile`

`vyrn run --profile` said how much each function did, but not who called it, how long it took, or what changed between two runs, and it had no output a tool could read.

## What changed

- `--profile` counts operations, calls, blocks and bytes per call path. It works for `vyrn test` too, with each test under its own name. The same input gives the same counts on every machine.
- `--profile=time` samples wall time on the module a plain run executes. Waiting in the host is a row of its own, under the function that waits.
- `vyrn profile` reads the last saved run without running it again: `--by`, `--function` (callers, callees, lines), `--compare`, `--json`, and `-o` for a `.cpuprofile` or `.heapprofile`.
- VS Code has Profile and Memory lenses that open the run in its own profile viewer.

One table, `METRICS`, says what a run can measure. The text, the JSON, the exports and the editor's lenses print what a profile holds, so a new metric is a row.

**Breaking:** `vyrn test --profile` now measures the tests; `VYRN_BUILD_PROFILE=1` prints the compile phases it used to. A profile saved by an older build does not read.

## Numbers

Time against a plain run, best of 3 on 4 cores:

| Program | Plain | `--profile` | `--profile=time` |
|---|---|---|---|
| `binarytrees` 18 (341 million calls) | 1.70 s | 6.66 s | 1.69 s |
| `nbody`, 8 million steps | 0.73 s | 1.01 s | 0.84 s |

The counted operations equal wasmtime's metered fuel on every corpus program. No refusal is lost or gained.

## Gates

- [x] `cargo fmt --check`, three manifests
- [x] `cargo build --release -p vyrn-cli`, 0 warnings
- [x] `cargo nextest run --release`: 2,097 passed
- [x] `VYRN_WASM_MANIFEST=check`: the wasm of every example is unchanged
- [x] Language server: 201 passed; JavaScript: 41 passed
- [ ] The other ignored suites and the corpus diff: left to CI

The VS Code commands were tested without an editor: their table, the steps they run and the exported files, not a click in VS Code.
