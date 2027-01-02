#!/usr/bin/env bash
# Claude hook: refuses `gh pr create` until scripts/check.sh has passed on
# exactly the files in the latest commit, unless GitHub's rules for main require
# the app's check. Reads the tool call as JSON.
set -euo pipefail
hooks=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=rules-for-main.sh
. "$hooks/rules-for-main.sh"

input=$(cat)
if ! grep -Eq 'gh.*(create|new)' <<<"$input"; then exit 0; fi

# Any unexpected failure must refuse the command. Claude Code ignores every
# exit status except 2.
trap 'status=$?; if [ $status -ne 0 ]; then [ $status -eq 2 ] || echo "The hook that looks for new pull requests failed, so this was refused." >&2; exit 2; fi' EXIT

commands=$(jq -r '.tool_input.command // empty' <<<"$input" \
  | perl "$hooks/commands.pl" "$(jq -r '.cwd' <<<"$input")")
while IFS=$'\t' read -r folder name rest; do
  if [ "$name" != gh ] || ! grep -Eq $'^pr\t(create|new)(\t|$)' <<<"$rest"; then continue; fi
  if [ "$folder" = '?' ] || ! cd "$folder"; then
    echo "Pull request refused: can't tell which folder this runs in. Go to the worktree first, then run 'gh pr create' on its own." >&2
    exit 2
  fi
  tree=$(git rev-parse 'HEAD^{tree}')
  checked=$(cat "$(git rev-parse --git-path fq-checked-tree)" 2>/dev/null || true)
  # Where GitHub requires App, it runs the same checks before anything merges.
  # If it does not answer, they must have passed here.
  if [ "$checked" != "$tree" ] && [ "$(app_required 2>/dev/null)" != yes ]; then
    echo "Pull request refused: scripts/check.sh has not passed on the files in the latest commit. Commit everything, run scripts/check.sh, then try again." >&2
    exit 2
  fi
done <<<"$commands"
