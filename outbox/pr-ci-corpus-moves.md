kind: pr
head: ci-corpus-moves
base: main
title: ci: a moved corpus root passes when a commit names it

The corpus job lets a moved root through only when a commit since the base names it in a `Corpus-Moves:` trailer. A PR that rewords a refusal on purpose can then pass CI gate and the merge queue. Every unstated move still fails.

## What changed

- `scripts/ci/corpus.sh` (new) runs both corpora and diffs them. It reads `Corpus-Moves: <root's path>` trailers from `git log BASE..HEAD`. It fails on a moved root that no trailer names, and lists a named root that did not move. The whole diff still goes into `corpus-diff`.
- `ci.yml`: the corpus step calls the script, and the head checkout uses `fetch-depth: 0` so the trailers are reachable.
- `AGENTS.md`: the corpus sentence names the trailer.

## Numbers

| | before | after |
|---|---|---|
| lines | | +45 / -11 (CI and docs) |
| refusals lost / gained | 0 / 0 | |

Checked against a fake corpus in a scratch repository: an unnamed move fails with its root listed, and the same move named in a trailer passes.

## Gates

- [x] `cargo fmt --all --check` (no Rust change)
- [x] `cargo build --release -p vyrn-cli`, 0 warnings (no Rust change)
- [ ] `cargo nextest run --release --workspace` (CI)
- [x] ignored suites with `VYRN_WASM_MANIFEST=check` (no compiler change)
- [ ] corpus diff against main, empty (this PR's own corpus job runs the new script)
