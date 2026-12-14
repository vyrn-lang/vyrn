kind: pr
head: ci-outbox-queue
base: main
title: ci: let the outbox add a pull request to the merge queue

The outbox gains `kind: queue`, which adds a reviewed pull request to main's merge queue, because a cloud session cannot call the GraphQL enqueue itself.

## What changed

- `scripts/ci/outbox.sh`: a `queue` file names `number` and the reviewed head `sha`. The job reads the pull request, refuses it if the head moved or it is closed, treats it as done if it is already queued or merged, and otherwise calls `enqueuePullRequest` with `expectedHeadOid` set to that sha.
- `.github/workflows/README.md` and `outbox.yml`: `OUTBOX_TOKEN` needs Contents read and write (and Merge queues read and write where the token page lists it).
- `AGENTS.md`: the outbox line names the new kind.

## Numbers

| | before | after |
|---|---|---|
| lines | | +30 net (scripts and docs) |
| refusals lost / gained | 0 / 0 | |

Checked against a stub `gh`: a matching head queues; a moved head, a missing or malformed sha, a sha on another kind, and a body are each refused.

## Gates

- [x] `cargo fmt --all --check` (no Rust change)
- [x] `cargo build --release -p vyrn-cli`, 0 warnings (no Rust change)
- [ ] `cargo nextest run --release --workspace` (CI)
- [x] ignored suites with `VYRN_WASM_MANIFEST=check` (no compiler change)
- [x] corpus diff against main, empty (no compiler change)

Before the first queue file: give `OUTBOX_TOKEN` Contents read and write.
