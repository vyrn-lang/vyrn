#!/bin/sh
# The ignored corpus judgments named as arguments, all at once under the
# pinned cargo-nextest, or with guardmut, the refusal-guard mutation run,
# which needs its own feature build. Run from the repository root.
set -eu
[ $# -gt 0 ] || { echo "usage: judgments.sh guardmut | <suite>..." >&2; exit 2; }
cd compiler
if [ "$*" = guardmut ]; then
  exec cargo test --quiet -p vyrn-cli --features guardmut --test guardmut -- --ignored --nocapture
fi
# One build of the suites and the vyrn binary, which resolves the runner.
cargo test --quiet -p vyrn-cli --test all --no-run
filter=
for t in "$@"; do
  [ "$t" != guardmut ] || { echo "guardmut runs alone: its feature build replaces the binary" >&2; exit 2; }
  filter="${filter:+$filter|}$t"
done
sh ../scripts/ci/nextest.sh run -p vyrn-cli --test all --no-fail-fast --status-level fail \
  --success-output final --run-ignored only -E "test(/^($filter)::/)"
