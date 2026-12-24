kind: pr
head: fetch-retry
base: main
title: Pinned downloads try again after a busy answer

A pinned download that meets a busy or failing server is tried again, and the site job keeps its downloads between runs.

## What changed

- `vyrn` passes `--retry 4` to curl, which tries again after a timeout, 408, 429 or a 5xx. A 404 still fails at once, and the SHA-256 check is unchanged.
- The site job caches `~/.vyrn/cache/sha256`, keyed on `vyrn.lock`. Each file there is named by its hash and checked on every read.

## Numbers

| | before | after |
|---|---|---|
| a server that answers 429 twice, then 200 | exit 22 | exit 0 after 1.0 s |
| a 404 | exit 22 | exit 22 |
| site builds that failed on an icon download today | 2 | |

The retry was measured with curl against a local server, since `fetch` takes only `https://` and `file://`.

## Gates

- [x] `cargo fmt --all --check`
- [x] `cargo build --release -p vyrn-cli`, 0 warnings
- [ ] `cargo nextest run --release --workspace`: CI; the remote, census and action pin tests pass here, 12 of 12
- [ ] ignored suites with `VYRN_WASM_MANIFEST=check`: CI
- [ ] corpus diff against main, empty or explained: CI
