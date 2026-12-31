#!/bin/sh
# Every example under vyrn run against examples/expected/. Run from the root.
# On failure it keeps fnvalarg's audited wasm, its stderr and any refused
# module in $RUNNER_TEMP/i444, or /tmp/i444 (#444: fnvalarg flakes on Linux).
set -eu
root=$PWD
keep=${RUNNER_TEMP:-/tmp}/i444
trap 'status=$?
if [ $status -ne 0 ]; then
  mkdir -p "$keep" && cd "$root/examples"
  VYRN_LEAK_CHECK=1 ../compiler/target/debug/vyrn build fnvalarg.vyrn --target wasm -o "$keep/fnvalarg.wasm" || true
  ../compiler/target/debug/vyrn run fnvalarg.vyrn > /dev/null 2> "$keep/fnvalarg.stderr" || true
  cp /tmp/vyrn-invalid-*.wasm "${TEMP:-/tmp}"/vyrn-invalid-*.wasm "$keep/" 2> /dev/null || true
fi' EXIT
cd compiler
[ -n "${VYRN_TESTS:-}" ] || cargo test --quiet --workspace --no-run
sh ../scripts/ci/nextest.sh debug run --success-output final --run-ignored only \
  -E 'package(vyrn-cli) & binary(all) & test(/^fixtures::/)'
