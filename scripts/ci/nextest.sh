#!/bin/sh
# Runs the pinned cargo-nextest with the arguments given, from compiler/,
# with the native route's two tools exported for tests that build outside
# this checkout. Needs target/debug/vyrn built. Run from compiler/.
set -eu
vyrn=target/debug/vyrn
# The runner's directory is the resolver's own last line, "<spec> -> <dir>":
# a find over ~/.vyrn/tools would also answer with a stale version.
line=$($vyrn update --locked cargo-nextest | tail -1)
dir=$(printf '%s' "${line#*-> }" | tr '\' '/')
[ -x "$dir/cargo-nextest" ] || [ -x "$dir/cargo-nextest.exe" ] || {
  echo "the pin resolved to a directory with no cargo-nextest in it: $line" >&2
  exit 1
}
# A test that builds natively does it in a scratch project, which pins
# nothing, so the paths are read off this checkout's pin and exported.
$vyrn update --locked wabt >/dev/null
$vyrn update --locked simde >/dev/null
VYRN_WASM2C=$($vyrn deps | awk '$1 == "wasm2c" { print $2 }')
VYRN_SIMDE=$($vyrn deps | awk '$1 == "simde" { print $2 }')
[ -n "$VYRN_WASM2C" ] && [ -n "$VYRN_SIMDE" ] || {
  echo "the pins did not resolve: wasm2c='$VYRN_WASM2C' simde='$VYRN_SIMDE'" >&2
  exit 1
}
export VYRN_WASM2C VYRN_SIMDE
# Called by path, because a Windows path in PATH splits at its drive colon.
exec "$dir/cargo-nextest" nextest "$@"
