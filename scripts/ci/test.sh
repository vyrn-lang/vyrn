#!/bin/sh
# The workspace suite: the formatting gate, then the workspace tests under
# the pinned cargo-nextest (nextest.sh). Run from the repository root.
set -eu
cd compiler
# vyrn-lsp and vyrn-genwasm sit outside the workspace, so the root fmt
# never reaches them.
cargo fmt --check
cargo fmt --check --manifest-path vyrn-lsp/Cargo.toml
cargo fmt --check --manifest-path vyrn-genwasm/Cargo.toml
# One build of every test target and the vyrn binary, so the crates compile
# side by side; the binary resolves the pinned runner, which finds them built.
# With VYRN_TESTS set, build.sh has built both.
[ -n "${VYRN_TESTS:-}" ] || cargo test --quiet --workspace --no-run
# nextest runs every test binary at once; cargo test runs them in series.
# VYRN_SHARD, "slice:k/N", runs only shard k of N; unset runs every test.
sh ../scripts/ci/nextest.sh debug run --no-fail-fast --status-level fail \
  --final-status-level slow ${VYRN_SHARD:+--partition "$VYRN_SHARD"}
