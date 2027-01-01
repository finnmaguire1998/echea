#!/usr/bin/env bash
# Checks that every commit in <head> but not in <base> has a sign-off.
# Merge commits are left out, because they add no work of their own.
# Usage: scripts/check-signoffs.sh [<base> <head>]
# Without a range, it checks what this branch adds to origin/main.
set -euo pipefail

commits=$(git rev-list --no-merges "${1:-origin/main}..${2:-HEAD}")
status=0
for commit in $commits; do
  # The same test as .githooks/commit-msg, but without -q. That stops reading at
  # the first match, which counts as a failure if there is a lot left to read.
  if ! git show -s --format=%B "$commit" | git interpret-trailers --parse --no-divider | grep -i '^Signed-off-by: .*<.*@.*>' >/dev/null; then
    echo "No Signed-off-by line: $(git show -s --format='%h %s' "$commit")" >&2
    status=1
  fi
done

if [ $status -eq 0 ]; then
  echo "Every commit is signed off."
else
  echo "Use 'git commit -s'. See CONTRIBUTING.md." >&2
fi
exit $status
