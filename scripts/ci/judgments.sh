#!/bin/sh
# The ignored corpus judgments named as arguments, all at once under the
# pinned cargo-nextest, or with guardmut, the refusal-guard mutation run,
# which needs its own feature build, or with stdproofs, the proof of every row
# of std/proofs.lock, minutes of search a release build runs. Run from the
# repository root.
set -eu
[ $# -gt 0 ] || { echo "usage: judgments.sh guardmut | stdproofs | <suite>..." >&2; exit 2; }
cd compiler
if [ "$*" = guardmut ]; then
  exec cargo test --quiet -p vyrn-cli --features guardmut --test guardmut -- --ignored --nocapture
fi
if [ "$*" = stdproofs ]; then
  exec cargo test --quiet --release -p vyrn-cli --test all -- --ignored --nocapture stdproofs::
fi
# One build of the suites and the vyrn binary, which resolves the runner.
cargo test --quiet -p vyrn-cli --test all --no-run
filter=
for t in "$@"; do
  case "$t" in guardmut | stdproofs) echo "$t runs alone: it has a build of its own" >&2; exit 2 ;; esac
  filter="${filter:+$filter|}$t"
done
sh ../scripts/ci/nextest.sh run -p vyrn-cli --test all --no-fail-fast --status-level fail \
  --success-output final --run-ignored only -E "test(/^($filter)::/)"
