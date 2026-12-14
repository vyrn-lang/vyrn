#!/bin/sh
# The corpus job: `vyrn check` over the corpus of the base tree (checked out
# at ./base) and of this commit, then `diff -r` of every root's stdout,
# stderr and exit code. A root only one side holds is a witness added or
# removed on purpose, pinned by its own suite: it is listed, not failed.
#
# A root both sides hold that moved fails the job, unless a commit between
# BASE and HEAD names it in a trailer, one root a line, as its repository path:
#
#   Corpus-Moves: compiler/vyrn-cli/tests/refusals/r129_a_construction_of_a_value_type.vyrn
#
# so a change that moves a sentence on purpose states it where it is made,
# and passes the merge queue. Every moved line still lands in corpus.diff,
# which the reviewer reads whole.
#
#   scripts/ci/corpus.sh BASE        run from the repository root, in CI
set -eu
base=$1
out=${RUNNER_TEMP:-/tmp}/corpus
sh scripts/check-corpus.sh base "$out/base"
sh scripts/check-corpus.sh . "$out/head"
# Each named root as its output files are named: the path, / written as _.
git log --format='%(trailers:key=Corpus-Moves,valueonly,separator=%x0A)' "$base..HEAD" |
  sed 's/[[:space:]]*$//' | grep . | tr / _ | sort -u > "$out/stated" || true
cd "$out"
diff -r base head > corpus.diff || true
grep '^Only in' corpus.diff || true
sed -nE 's#^diff -r base/(.*)\.(code|err|out) head/.*#\1#p' corpus.diff | sort -u > moved
unstated=$(comm -23 moved stated)
unused=$(comm -13 moved stated)
[ -z "$unused" ] || printf 'stated in a Corpus-Moves trailer, but did not move:\n%s\n' "$unused"
if [ -n "$(cat moved)" ]; then
  cat corpus.diff
  if [ -n "$unstated" ]; then
    printf 'moved, and no Corpus-Moves trailer names it:\n%s\n' "$unstated" >&2
    exit 1
  fi
  echo "every moved root is stated in a Corpus-Moves trailer"
fi
