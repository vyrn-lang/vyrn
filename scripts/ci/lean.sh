#!/bin/sh
# Re-checks every theorem Vyrn proves with a checker that shares no code
# with vyrn-logic: nanoda_bin from Lean's toolchain, pinned by version and
# sha256 in compiler/vyrn-logic/logic/vyrn.json and vyrn.lock. The roots are
# the exported rows of tests/pins/lean-export.tsv, which the leanexport test
# holds; each export must check whole, every constant the pin counts. Then
# the std/logic exports the compiler is built from. Run from the repository
# root.
set -eu
command -v zstd > /dev/null || { sudo apt-get update -qq && sudo apt-get install -yqq zstd; }
repo=$PWD
cd compiler
cargo build --quiet -p vyrn-cli
cargo test --quiet -p vyrn-cli --test all -- --ignored leanexport::
vyrn=$repo/compiler/target/debug/vyrn
line=$(cd vyrn-logic/logic && "$vyrn" update --locked lean | tail -1)
nanoda=$(printf '%s' "${line#*-> }")/lean-4.36.0-linux/bin/nanoda_bin
[ -x "$nanoda" ] || { echo "the pin resolved to no nanoda_bin: $line" >&2; exit 1; }
out=${RUNNER_TEMP:-/tmp}/lean-export
mkdir -p "$out"
cd "$repo"

# check <export> <constants or empty>: nanoda_bin accepts the export, under
# the three axioms the logic kernel admits, and checked that many constants.
check() {
  cat > "$out/config.json" <<JSON
{"export_file_path":"$1","use_stdin":false,
 "permitted_axioms":["propext","Classical.choice","Quot.sound"],
 "unpermitted_axiom_hard_error":true,"nat_extension":true,
 "string_extension":true,"print_success_message":true}
JSON
  said=$("$nanoda" "$out/config.json" 2>&1) || {
    printf '%s: nanoda_bin refused it\n%s\n' "$1" "$said" >&2
    return 1
  }
  got=$(printf '%s\n' "$said" | sed -n 's/^Checked \([0-9]*\) declarations with no typechecker errors.*/\1/p')
  if [ -z "$got" ] || { [ -n "$2" ] && [ "$got" != "$2" ]; }; then
    printf '%s: want %s constants checked\n%s\n' "$1" "${2:-every}" "$said" >&2
    return 1
  fi
  echo "$1: $got constants checked"
}

failed=0
rows=$(awk -F '\t' '$2 == "exported" { print $1 "\t" $5 }' compiler/vyrn-cli/tests/pins/lean-export.tsv)
[ -n "$rows" ] || { echo "lean-export.tsv lists no exported root" >&2; exit 1; }
tab=$(printf '\t')
while IFS=$tab read -r root constants; do
  file=$out/$(printf '%s' "$root" | tr '/' '_').ndjson
  "$vyrn" emit-lean "$root" > "$file" 2> "$out/said" || {
    cat "$out/said" >&2
    failed=1
    continue
  }
  check "$file" "$constants" || failed=1
done <<ROWS
$rows
ROWS
for file in compiler/vyrn-logic/logic/*.ndjson; do
  check "$repo/$file" "" || failed=1
done
exit $failed
