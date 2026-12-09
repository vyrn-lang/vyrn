#!/bin/sh
# The ignored corpus judgments: kernel, core tables, effects, typed, the
# test sweep, the parallel placer, the check verdicts, fn verdicts, given,
# canon and the syntax gate, then the refusal-guard mutation run. Run from
# the repository root.
set -eu
cd compiler
for t in kernel coretables effects typed testsweep parallel verdicts fnverdicts given canon syntaxgate; do
  echo "== $t =="
  cargo test --quiet -p vyrn-cli --test "$t" -- --ignored --nocapture
done
# Last: its feature build replaces the binary the suites above test.
echo "== guardmut =="
cargo test --quiet -p vyrn-cli --features guardmut --test guardmut -- --ignored --nocapture
