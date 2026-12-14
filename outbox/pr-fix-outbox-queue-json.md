kind: pr
head: fix-outbox-queue-json
base: main
title: fix(ci): the outbox's queue reads the pull request from a file

The first `kind: queue` delivery (#472) failed with jq's "control characters must be escaped", because dash's `echo` expanded `\n` in the PR body. The PR's JSON now goes to a file.

## What changed

- `scripts/ci/outbox.sh`: the queue branch writes `gh api pulls/N` to `$tmp/pr.json` and reads each field from it with jq, in place of `echo "$pr" | jq`.

## Numbers

| | before | after |
|---|---|---|
| lines | | +3 / -6 |
| refusals lost / gained | 0 / 0 | |

Checked with dash against the real #472, with a stub for the two GraphQL calls: main's script fails with the same parse error as run 49229088458, and this one queues.

## Gates

- [x] `cargo fmt --all --check` (no Rust change)
- [x] `cargo build --release -p vyrn-cli`, 0 warnings (no Rust change)
- [ ] `cargo nextest run --release --workspace` (CI)
- [x] ignored suites with `VYRN_WASM_MANIFEST=check` (no compiler change)
- [x] corpus diff against main, empty (no compiler change)
