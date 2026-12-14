#!/bin/sh
# The ignored corpus judgments named as arguments, then, if guardmut is one
# of them, the refusal-guard mutation run. CI splits the suites over parallel
# jobs, and its matrix names each job's suites. Run from the repository root.
set -eu
[ $# -gt 0 ] || { echo "usage: judgments.sh <suite>..." >&2; exit 2; }
cd compiler
mut=
for t in "$@"; do
  case $t in
  guardmut) mut=1 ;;
  *)
    echo "== $t =="
    cargo test --quiet -p vyrn-cli --test "$t" -- --ignored --nocapture
    ;;
  esac
done
# Last: its feature build replaces the binary the suites above test.
if [ -n "$mut" ]; then
  echo "== guardmut =="
  cargo test --quiet -p vyrn-cli --features guardmut --test guardmut -- --ignored --nocapture
fi
