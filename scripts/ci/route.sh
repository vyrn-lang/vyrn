#!/bin/sh
# The native route and what needs its tools: the route harness (wasm2c and
# clang against the wasmtime CLI), the exit-residue ratchet, the ownership
# shape sweep, the codegen tests that need wasmtime, universal pages and the
# native bench harness. Run from the repository root with one part: "route"
# runs the route harness, the residue ratchet and the bench harness, "sweep"
# the rest, so CI runs the two halves at once. Each tool resolves through
# vyrn.lock; clang is discovered, and installed where it is missing.
# On failure it keeps fnvalarg's route build, its stderr and any refused
# module in $RUNNER_TEMP/i444, or /tmp/i444 (#444: fnvalarg flakes on Linux).
set -eu
part=${1:?usage: route.sh route|sweep}
case $part in route | sweep) ;; *) echo "no part named $part" >&2; exit 2 ;; esac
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
cargo build --quiet --release -p vyrn-cli
vyrn=target/release/vyrn
# Fetches only what vyrn.lock pins for this platform and verifies each byte.
$vyrn update --locked
case $part in
route)
  cargo test --quiet --release -p vyrn-cli --test route -- --ignored --nocapture
  # Every corpus program under the accounting allocator, on both engines,
  # against tests/pins/residue-baseline.tsv.
  cargo test --quiet --release -p vyrn-cli --test residue -- --ignored --nocapture
  # The bench harness builds in scratch projects, which pin nothing.
  VYRN_WASM2C=$($vyrn deps | awk '$1 == "wasm2c" { print $2 }')
  VYRN_SIMDE=$($vyrn deps | awk '$1 == "simde" { print $2 }')
  [ -n "$VYRN_WASM2C" ] && [ -n "$VYRN_SIMDE" ] || {
    echo "the pins did not resolve: wasm2c='$VYRN_WASM2C' simde='$VYRN_SIMDE'" >&2
    exit 1
  }
  export VYRN_WASM2C VYRN_SIMDE
  # Names a root program picks can collide with what the harness injects;
  # these tests pick them on purpose.
  cargo test --quiet --release -p vyrn-cli --test benching -- --ignored
  ;;
sweep)
  cargo test --quiet --release -p vyrn-cli --test shapesweep -- --ignored --nocapture
  cargo test --quiet --release -p vyrn-codegen -- --ignored --nocapture
  cargo test --quiet --release -p vyrn-cli --test universal_pages -- --ignored
  ;;
esac
