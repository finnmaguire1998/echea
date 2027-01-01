#!/usr/bin/env bash
# Tests check-post.py, the hook that stops a failing ticket before it is posted.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cp "$root/scripts/fixtures/task.md" "$tmp/good.md"
host='claude'
{ cat "$tmp/good.md"; echo "See https://$host.ai/code/session_abc"; } >"$tmp/link.md"
echo 'Too short to be a ticket.' >"$tmp/short.md"
failures=0
count=0

# Usage: run <json of the tool call>
run() { CLAUDE_PROJECT_DIR="$root" "$here/check-post.py" <<<"$1" >"$tmp/out" 2>&1; }
bash_call() { jq -n --arg cwd "$tmp" --arg command "$1" '{cwd: $cwd, tool_name: "Bash", tool_input: {command: $command}}'; }

expect() { # <status> <name> <json>
  count=$((count + 1))
  run "$3"
  local status=$?
  if [ $status -ne "$1" ]; then
    failures=$((failures + 1))
    echo "FAILED: $2: expected $1, got $status: $(cat "$tmp/out")" >&2
  fi
}
allows() { expect 0 "$1" "$(bash_call "$2")"; }
refuses() { expect 2 "$1" "$(bash_call "$2")"; }

t="--title 'Move drum pads from the keyboard'"
l="--label 'size: S'"

allows "a good ticket" "gh issue create $t --body-file good.md $l"
refuses "a ticket with a Claude link" "gh issue create $t --body-file link.md $l"
refuses "a ticket without sections" "gh issue create $t --body-file short.md $l"
refuses "a ticket without a size label" "gh issue create $t --body-file good.md"
refuses "a body given in the command" "gh issue create $t $l --body 'Too short'"
refuses "the short options" "gh issue create -t 'Move drum pads' -F short.md -l 'size: S'"
refuses "options written with =" "gh issue create --title='Move drum pads' --body-file=short.md --label='size: S'"
refuses "after cd" "cd $tmp && gh issue create $t --body-file link.md $l"
refuses "inside bash -c" "bash -c \"gh issue create $t --body-file link.md $l\""
refuses "text that is only known when it runs" "gh issue create $t $l --body \"\$(cat good.md)\""
refuses "text from standard input" "gh issue create $t $l --body-file -"
refuses "a file that is not there" "gh issue create $t $l --body-file none.md"
refuses "a file written by the same command" "cp link.md good2.md; gh issue create $t $l --body-file good2.md"
refuses "no body at all" "gh issue create $t $l"

allows "editing only labels" "gh issue edit 3 --add-label blocked"
allows "a good edit" "gh issue edit 3 --body-file good.md"
refuses "a bad edit" "gh issue edit 3 --body-file link.md"
refuses "a bad new title" "gh issue edit 3 --title 'As in Logic Pro'"
allows "a short comment" "gh issue comment 3 --body 'Done.'"
refuses "a comment with a Claude link" "gh issue comment 3 --body 'https://$host.ai/chat/abc'"
allows "a plain pull request" "gh pr create --title 'Add a swap action' --body 'Pads can change places.'"
refuses "a pull request with a Claude link" "gh pr create --title 'Add a swap action' --body 'https://$host.ai/code/x'"

api='gh api repos/finnmaguire1998/echea'
allows "a good ticket through the API" "$api/issues -f title='Move drum pads' -F body=@good.md -f 'labels[]=size: S'"
refuses "a bad ticket through the API" "$api/issues -f title='Move drum pads' -F body=@link.md -f 'labels[]=size: S'"
refuses "the API with -X" "gh api -X POST repos/{owner}/{repo}/issues -f title=wip -f body=short"
refuses "an API edit" "gh api -X PATCH repos/finnmaguire1998/echea/issues/3 -F body=@link.md"
refuses "an API comment" "$api/issues/3/comments -f body='https://$host.ai/chat/abc'"
refuses "an API pull request edit" "gh api -X PATCH repos/finnmaguire1998/echea/pulls/3 -f body='https://$host.ai/chat/abc'"
refuses "the API reading a whole file of fields" "$api/issues --input post.json"
allows "reading tickets" "$api/issues --jq '.[].title'"
allows "reading one with a query" "gh api -X GET repos/finnmaguire1998/echea/issues -f state=all"
allows "adding a label" "$api/issues/3/labels -f 'labels[]=blocked'"
allows "a ticket in another repository" "gh api repos/someone/else/issues -f title=x -f body=y"
allows "another repository by option" "gh issue create --repo someone/else --title x --body y"
allows "a command that is not about tickets" "git status && ls"
allows "a file that only mentions the command" "cat > notes.md <<'EOF'
gh issue create --title x
EOF"

tool() { jq -n --arg name "$1" --arg body "$2" '{tool_name: $name, tool_input: {owner: "finnmaguire1998", repo: "echea", title: "Move drum pads", body: $body, labels: ["size: S"]}}'; }
expect 0 "a good ticket through a GitHub tool" "$(tool mcp__github__create_issue "$(cat "$tmp/good.md")")"
expect 2 "a bad ticket through a GitHub tool" "$(tool mcp__github__create_issue "$(cat "$tmp/link.md")")"
expect 2 "input that cannot be read" "not json"

echo "$((count - failures)) of $count tests passed."
[ $failures -eq 0 ]
