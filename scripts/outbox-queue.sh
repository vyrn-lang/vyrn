#!/bin/sh
# Queues each FILE as outbox/<its name> on the outbox branch, in one commit,
# for .github/workflows/outbox.yml to deliver. scripts/ci/outbox.sh states
# the file format. A queued file of the same name is replaced.
#
#   sh scripts/outbox-queue.sh FILE...
#
# Run from any checkout of this repository; the work tree, the index and the
# current branch stay untouched. The commit carries main's copy of the
# workflow file, because a push runs the workflow file of the pushed commit.
set -eu
[ $# -gt 0 ] || { echo "usage: sh scripts/outbox-queue.sh FILE..." >&2; exit 2; }
for f in "$@"; do
  [ -f "$f" ] || { echo "not a file: $f" >&2; exit 2; }
done

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
export GIT_INDEX_FILE="$tmp/index"
git fetch -q origin main
workflow=$(git rev-parse FETCH_HEAD:.github/workflows/outbox.yml)

# A push that lands between the fetch and ours rejects ours, so fetch again
# and rebuild on the new tip.
for _ in 1 2 3 4 5; do
  if git ls-remote --exit-code -q origin refs/heads/outbox > /dev/null; then
    git fetch -q origin outbox
    parent=$(git rev-parse FETCH_HEAD)
    git read-tree "$parent"
  else
    parent=
    git read-tree --empty
  fi
  git update-index --add --cacheinfo "100644,$workflow,.github/workflows/outbox.yml"
  names=
  for f in "$@"; do
    name=outbox/$(basename "$f")
    git update-index --add --cacheinfo "100644,$(git hash-object -w "$f"),$name"
    names="$names $name"
  done
  commit=$(git commit-tree "$(git write-tree)" ${parent:+-p "$parent"} -m "outbox: queue$names")
  if git push -q origin "$commit:refs/heads/outbox"; then
    echo "queued$names"
    exit 0
  fi
done
echo "outbox: five pushes were rejected" >&2
exit 1
