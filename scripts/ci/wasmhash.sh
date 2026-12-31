#!/bin/sh
# Every example's wasm against tests/pins/wasm-sha256.tsv, which a release
# build wrote: a leg that differs names the example. Run from the root.
set -eu
cd compiler
[ -n "${VYRN_TESTS:-}" ] || cargo test --quiet --workspace --no-run
export VYRN_WASM_MANIFEST=check
sh ../scripts/ci/nextest.sh debug run --success-output final --run-ignored only \
  -E 'package(vyrn-cli) & binary(all) & test(/^wasmhash::/)'
