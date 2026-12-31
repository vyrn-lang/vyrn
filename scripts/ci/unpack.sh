#!/bin/sh
# Puts the vyrn that build.sh wrote to compiler/target/built in place, for a
# job that downloaded that directory, and sets VYRN_TESTS for its later steps.
# nextest.sh unpacks the test binaries; vyrn resolves nextest, so it goes
# first, and an artifact keeps no file mode. Run from the repository root:
#
#   scripts/ci/unpack.sh debug|release
set -eu
dir=compiler/target/${1:?usage: unpack.sh debug|release}
mkdir -p "$dir"
for vyrn in compiler/target/built/vyrn compiler/target/built/vyrn.exe; do
  [ ! -f "$vyrn" ] || { cp "$vyrn" "$dir/"; chmod +x "$dir/${vyrn##*/}"; }
done
echo "VYRN_TESTS=target/built" >> "$GITHUB_ENV"
