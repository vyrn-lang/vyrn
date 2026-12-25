kind: pr
number: 538
title: feat(profile): vyrn serve and vyrn dev are profiled while they run

`vyrn serve --profile=time app.vyrn` (or `--profile` for counts) measures the server, and `vyrn profile app.vyrn` in another terminal reports every request so far.

## What changed

- `vyrn serve` and `vyrn dev` take `--profile` and `--profile=time`. The server saves its profile after an answer, then rests 19 times as long as the save took. Each `vyrn dev` build starts a new profile.
- The time between two calls into the program is in no row, so an idle server shows no time. `live` is what the program holds now, so a row that grows with the requests is a leak.
- `vyrn dev` measures the server only. The browser client is built without counters.
- `--workers` is refused beside a profile, because a profile measures one instance.
- `--profile` may follow the file for every command but `run`, which hands its later flags to the program.
- The docs say how to sample a native binary with perf, VTune or Instruments. Two existing settings give them the Vyrn names, so `vyrn` gets no second sampler.

## Numbers

| | before | after |
|---|---|---|
| a 2 ms request, sampled (median of 1,000, best of 3, 4 cores) | 1.91 ms | 1.98 ms |
| the same request, counted | 1.91 ms | 4.56 ms |
| sampled time, of the time spent in the guest | | 98% |

Self time in five benchmarks, native against `--profile=time`: nbody and fannkuch keep their hottest function; `malloc` in binarytrees is 37% natively and 11% in the engine. The native side has 12 to 288 samples per program.

## Gates

- [x] `cargo fmt --all --check`
- [x] `cargo build --release -p vyrn-cli`, 0 warnings
- [x] `cargo nextest run --release --workspace` on Linux: 2,178 of 2,178 at the first commit; the second adds a docs section and one test, which passes
- [ ] ignored suites with `VYRN_WASM_MANIFEST=check`: left to CI
- [ ] corpus diff against main: left to CI; no emitted code changes
