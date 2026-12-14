#!/bin/sh
# Performs the GitHub writes queued under outbox/ on the outbox branch.
#
#   scripts/ci/outbox.sh         delivers every queued file, then pushes one
#                                commit that deletes the delivered ones
#   scripts/ci/outbox.sh FILE    delivers FILE alone and deletes nothing
#
# Run from a checkout of this repository, with GH_TOKEN and GH_REPO set.
# .github/workflows/outbox.yml runs the first form on every push to outbox.
#
# A file is a header, one blank line, then the body, sent byte for byte:
#
#   kind: pr | issue | comment | queue
#   number: N        the pull request or issue to write to
#   head: BRANCH     pr only, instead of number
#   base: BRANCH     pr with head only; main if absent
#   title: TEXT      pr and issue; comment takes none
#   state: open | closed
#                    pr and issue with number; the state is unchanged if absent
#   sha: SHA         queue only: the head commit that was reviewed
#
# Each key appears at most once. A header states the whole result, so a
# delivery is safe to repeat:
#   pr, head      edits the open pull request from BRANCH, or opens one
#   pr, number    sets the title and body of pull request N
#   issue         without number, edits the token owner's open issue of that
#                 title, or opens one; with number, sets issue N
#   comment       comments on issue or pull request N, unless the token
#                 owner already left a comment with this body
#   queue         adds pull request N to the merge queue, unless it is
#                 already queued or merged; refused while its head is not
#                 SHA, so a push after the review is never queued. The body
#                 is empty.
# A file that fails stays queued, and the job fails. Queue a corrected file
# under the same name to replace it.
set -eu

if [ $# -eq 0 ]; then
  git fetch -q origin outbox
  tip=$(git rev-parse FETCH_HEAD)
  box=$(mktemp -d)
  trap 'rm -rf "$box"' EXIT
  if git rev-parse -q --verify "$tip:outbox" > /dev/null; then
    git archive "$tip" outbox | tar -x -C "$box"
  fi
  delivered=$box/delivered
  : > "$delivered"
  failed=0
  for f in "$box"/outbox/*; do
    [ -f "$f" ] || continue
    name=${f#"$box"/}
    echo "== $name"
    if sh "$0" "$f"; then
      echo "$name $(git rev-parse "$tip:$name")" >> "$delivered"
    else
      failed=1
    fi
  done
  # Delete each delivered file from the branch's tip, unless a later push
  # replaced it: a replaced file is a new message. A push that lands between
  # the fetch and our push rejects ours, so fetch again and rebuild.
  export GIT_INDEX_FILE="$box/index"
  export GIT_AUTHOR_NAME='github-actions[bot]'
  export GIT_AUTHOR_EMAIL='41898282+github-actions[bot]@users.noreply.github.com'
  export GIT_COMMITTER_NAME="$GIT_AUTHOR_NAME" GIT_COMMITTER_EMAIL="$GIT_AUTHOR_EMAIL"
  pushed=0
  for _ in 1 2 3 4 5; do
    git fetch -q origin outbox
    tip=$(git rev-parse FETCH_HEAD)
    git read-tree "$tip"
    while read -r name blob; do
      if [ "$(git rev-parse -q --verify "$tip:$name" || true)" = "$blob" ]; then
        git update-index --force-remove "$name"
      fi
    done < "$delivered"
    tree=$(git write-tree)
    if [ "$tree" = "$(git rev-parse "$tip^{tree}")" ]; then pushed=1; break; fi
    commit=$(git commit-tree "$tree" -p "$tip" -m "outbox: delivered")
    if git push -q origin "$commit:refs/heads/outbox"; then pushed=1; break; fi
  done
  [ "$pushed" = 1 ] || { echo "outbox: could not delete the delivered files" >&2; exit 1; }
  exit "$failed"
fi

f=$1
fail() { echo "${f##*/}: $*" >&2; exit 1; }
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
sed '/^$/q' "$f" | sed '/^$/d' > "$tmp/header"
sed '1,/^$/d' "$f" > "$tmp/body"
[ -s "$tmp/header" ] || fail "no header"

kind='' number='' head='' base='' title='' state='' sha=''
while IFS= read -r line; do
  case $line in *:*) ;; *) fail "header line without a colon: $line" ;; esac
  key=${line%%:*}
  value=${line#*:}
  value=${value#"${value%%[! ]*}"}
  case $key in
    kind | number | head | base | title | state | sha) ;;
    *) fail "unknown key: $key" ;;
  esac
  eval "[ -z \"\$$key\" ]" || fail "key given twice: $key"
  [ -n "$value" ] || fail "empty value: $key"
  eval "$key=\$value"
done < "$tmp/header"

case $number in *[!0-9]*) fail "number is not a number: $number" ;; esac
case $state in '' | open | closed) ;; *) fail "state is not open or closed: $state" ;; esac
case $sha in '' | ????????????????????????????????????????) ;; *) fail "sha is not 40 hex digits: $sha" ;; esac
case $sha in *[!0-9a-f]*) fail "sha is not 40 hex digits: $sha" ;; esac
[ -z "$sha" ] || [ "$kind" = queue ] || fail "only kind queue takes sha"
[ -z "$state" ] || [ -n "$number" ] || fail "state needs number"
need() { [ -n "$2" ] || fail "kind $kind needs $1"; }
none() { [ -z "$2" ] || fail "kind $kind takes no $1"; }
case $kind in
  pr)
    need title "$title"
    [ -n "$head" ] && [ -n "$number" ] && fail "kind pr takes head or number, not both"
    [ -n "$head" ] || [ -n "$number" ] || fail "kind pr needs head or number"
    [ -z "$number" ] || none base "$base"
    ;;
  issue) need title "$title"; none head "$head"; none base "$base" ;;
  comment)
    need number "$number"; none title "$title"; none state "$state"; none head "$head"; none base "$base"
    [ -s "$tmp/body" ] || fail "kind comment needs a body"
    ;;
  queue)
    need number "$number"; need sha "$sha"; none title "$title"; none state "$state"; none head "$head"; none base "$base"
    [ ! -s "$tmp/body" ] || fail "kind queue takes no body"
    ;;
  '') fail "no kind" ;;
  *) fail "unknown kind: $kind" ;;
esac

repo=repos/$GH_REPO
send() { # METHOD PATH JQ-FILTER: sends the filter's object, prints html_url
  jq -n --arg title "$title" --arg head "$head" --arg base "${base:-main}" \
    --arg state "$state" --rawfile body "$tmp/body" \
    "$3"' + if $state == "" then {} else {state: $state} end' |
    gh api -X "$1" "$2" --input - --jq .html_url
}
case $kind in
  pr)
    if [ -z "$number" ]; then
      number=$(gh api "$repo/pulls?state=open&head=${GH_REPO%%/*}:$head" --jq '.[0].number // empty')
    fi
    if [ -n "$number" ]; then
      send PATCH "$repo/pulls/$number" '{title: $title, body: $body}'
    else
      send POST "$repo/pulls" '{title: $title, body: $body, head: $head, base: $base}'
    fi
    ;;
  issue)
    if [ -z "$number" ]; then
      me=$(gh api user --jq .login)
      number=$(gh api --paginate "$repo/issues?state=open&creator=$me&per_page=100" |
        jq -rs --arg t "$title" 'add | map(select(.pull_request == null and .title == $t)) | .[0].number // empty')
    fi
    if [ -n "$number" ]; then
      send PATCH "$repo/issues/$number" '{title: $title, body: $body}'
    else
      send POST "$repo/issues" '{title: $title, body: $body}'
    fi
    ;;
  comment)
    me=$(gh api user --jq .login)
    # Compared without trailing whitespace, so that a file's final newline
    # never makes a repeat look new.
    seen=$(gh api --paginate "$repo/issues/$number/comments?per_page=100" |
      jq -rs --arg me "$me" --rawfile body "$tmp/body" \
        'def t: sub("\\s+$"; ""); add | map(select(.user.login == $me and (.body | t) == ($body | t))) | .[0].html_url // empty')
    if [ -n "$seen" ]; then
      echo "$seen (already there)"
    else
      send POST "$repo/issues/$number/comments" '{body: $body}'
    fi
    ;;
  queue)
    # A file, not a shell variable: dash's echo turns a body's \n into a
    # newline, and jq refuses the control character.
    gh api "$repo/pulls/$number" > "$tmp/pr.json"
    url=$(jq -r .html_url "$tmp/pr.json")
    if [ "$(jq -r .merged "$tmp/pr.json")" = true ]; then echo "$url (already merged)"; exit 0; fi
    [ "$(jq -r .state "$tmp/pr.json")" = open ] || fail "pull request $number is closed"
    [ "$(jq -r .head.sha "$tmp/pr.json")" = "$sha" ] || fail "head of $number is not $sha"
    queued=$(gh api graphql -f id="$(jq -r .node_id "$tmp/pr.json")" \
      -f query='query($id: ID!) { node(id: $id) { ... on PullRequest { isInMergeQueue } } }' \
      --jq .data.node.isInMergeQueue)
    if [ "$queued" = true ]; then echo "$url (already queued)"; exit 0; fi
    gh api graphql -f id="$(jq -r .node_id "$tmp/pr.json")" -f sha="$sha" \
      -f query='mutation($id: ID!, $sha: GitObjectID!) { enqueuePullRequest(input: {pullRequestId: $id, expectedHeadOid: $sha}) { mergeQueueEntry { position } } }' \
      --jq '.data.enqueuePullRequest.mergeQueueEntry.position' > "$tmp/position"
    echo "$url (queued at position $(cat "$tmp/position"))"
    ;;
esac
