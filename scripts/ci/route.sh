#!/bin/sh
# The native route and what needs its tools: the route harness (wasm2c and
# clang against the wasmtime CLI), the exit-residue ratchet, the ownership
# shape sweep, the codegen tests that need wasmtime, universal pages, the
# instructions of vyrn-x64 and the native bench harness. Run from the repository root with one part: "route"
# runs the route harness, "residue" the ratchet and the bench harness, "sweep"
# the rest, so CI runs the three at once. Each tool resolves through
# vyrn.lock; clang is discovered, and installed where it is missing.
# On failure it keeps fnvalarg's route build, its stderr and any refused
# module in $RUNNER_TEMP/i444, or /tmp/i444 (#444: fnvalarg flakes on Linux).
set -eu
part=${1:?usage: route.sh route|residue|sweep}
case $part in route | residue | sweep) ;; *) echo "no part named $part" >&2; exit 2 ;; esac
root=$PWD
keep=${RUNNER_TEMP:-/tmp}/i444
trap 'status=$?
if [ $status -ne 0 ]; then
  mkdir -p "$keep" && cp /tmp/vyrn-residue-*/fnvalarg* "$keep/" 2> /dev/null || true
  (cd "$root/examples" && "$keep/fnvalarg.exe" > /dev/null 2> "$keep/fnvalarg.stderr") || true
  cp /tmp/vyrn-invalid-*.wasm "$keep/" 2> /dev/null || true
fi' EXIT
command -v clang > /dev/null || { sudo apt-get update -qq && sudo apt-get install -yqq clang; }
cd compiler
# Release throughout: each part then builds the compiler once. The debug
# profile's checks reach a gate in the workspace suite.
[ -n "${VYRN_TESTS:-}" ] || cargo build --quiet --release -p vyrn-cli
# Fetches only what vyrn.lock pins for this platform and verifies each byte.
target/release/vyrn update --locked
# `ignored FILTER`: the ignored tests FILTER names, each with its output.
ignored() {
  sh ../scripts/ci/nextest.sh release run --no-fail-fast --success-output final \
    --run-ignored only -E "$1"
}
case $part in
route) ignored 'package(vyrn-cli) & binary(route)' ;;
residue)
  # Every corpus program under the accounting allocator, on both engines,
  # against tests/pins/residue-baseline.tsv.
  ignored 'package(vyrn-cli) & binary(residue)'
  # Names a root program picks can collide with what the harness injects;
  # these tests pick them on purpose.
  ignored 'package(vyrn-cli) & binary(benching)'
  ;;
sweep)
  ignored 'package(vyrn-cli) & binary(shapesweep)'
  ignored 'package(vyrn-codegen) | (package(vyrn-cli) & binary(universal_pages))'
  # The machine code of `vyrn build --quick`, instruction by instruction.
  ignored 'package(vyrn-x64) & test(=each_instruction_gives_what_wasmtime_gives)'
  ;;
esac
