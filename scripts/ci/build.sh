#!/bin/sh
# Builds what the test jobs of one profile run, once: every test binary as a
# nextest archive, and vyrn, which resolves the pinned nextest. `debug` holds
# the workspace, `release` the two crates whose ignored suites need it. Both
# land in compiler/target/built. A job that downloads it runs unpack.sh and then
# its own script, which builds nothing. Run from the repository root.
set -eu
profile=${1:?usage: build.sh debug|release}
case $profile in
debug) what=--workspace ;;
release) what='--release -p vyrn-cli -p vyrn-codegen -p vyrn-x64' ;;
*) echo "no profile named $profile" >&2; exit 2 ;;
esac
cd compiler
out=target/built
mkdir -p "$out"
cargo test --quiet $what --no-run
sh ../scripts/ci/nextest.sh "$profile" archive $what --archive-file "$out/tests.tar.zst"
for vyrn in target/"$profile"/vyrn target/"$profile"/vyrn.exe; do
  [ ! -f "$vyrn" ] || cp "$vyrn" "$out/"
done
