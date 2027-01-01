#!/usr/bin/env bash
# Moves an issue to a column of the project board.
# Usage: scripts/board.sh <issue number> <Backlog|Ready|In progress|Review|Done>
# Adds the issue to the board first if it is not there. Uses only GitHub's REST
# interface, because every session shares the small hourly allowance of the other one.
set -euo pipefail

usage() { sed -n '2,3p' "$0" >&2; exit 2; }
if [ $# -ne 2 ]; then usage; fi
issue=$1
status=$2
case $issue in '' | *[!0-9]*) usage ;; esac
owner=finnmaguire1998
board=users/$owner/projectsV2/4

field=$(gh api "$board/fields" --jq '.[] | select(.name == "Status")')
option_id=$(jq -r --arg s "$status" '.options[] | select(.name.raw == $s) | .id' <<<"$field")
if [ -z "$option_id" ]; then
  echo "No column called '$status'. Choose from: $(jq -r '[.options[].name.raw] | join(", ")' <<<"$field")" >&2
  exit 1
fi

# The board also holds issues of other repositories, whose numbers can be the same.
item_id=$(gh api --paginate "$board/items?per_page=100" --jq ".[] | select(.content.number == $issue
  and (.content.repository_url | tostring | endswith(\"/$owner/echea\"))) | .id")
if [ -z "$item_id" ]; then
  # The board wants the issue's own id, not its number.
  issue_id=$(gh api "repos/$owner/echea/issues/$issue" --jq .id)
  item_id=$(gh api -X POST "$board/items" -f type=Issue -F id="$issue_id" --jq .id)
fi

jq -n --argjson f "$(jq .id <<<"$field")" --arg v "$option_id" '{fields: [{id: $f, value: $v}]}' \
  | gh api -X PATCH "$board/items/$item_id" --input - >/dev/null
echo "Issue $issue is now in $status."
