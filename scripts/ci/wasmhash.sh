#!/bin/sh
# Every example's wasm against tests/pins/wasm-sha256.tsv, which a release
# build wrote: a leg that differs names the example. Run from the root.
set -eu
cd compiler
VYRN_WASM_MANIFEST=check cargo test --quiet -p vyrn-cli --test all -- --ignored wasmhash::
