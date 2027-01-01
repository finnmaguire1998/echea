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
cp "$root/scripts/fixtures/pull-request.md" "$tmp/pr.md"
echo 'mutation { createIssue(input: {}) { clientMutationId } }' >"$tmp/m.graphql"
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
allows "a good pull request" "gh pr create --title 'feat: swap two pads' --body-file pr.md"
allows "a draft" "gh pr create --draft --title 'feat: swap two pads' --body-file pr.md"
allows "after a push" "git push -u origin x && gh pr create --title 'feat: swap two pads' --body-file pr.md"
refuses "a pull request without sections" "gh pr create --title 'feat: swap two pads' --body 'Pads can change places.'"
refuses "a bad pull request title" "gh pr edit 3 --title 'stuff'"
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

# Found in review.
x='link.md'
url="https://$host.ai/chat/abc"
refuses "a variable as the number" "$api/issues/\$N -X PATCH -F body=@$x"
refuses "a variable as the repository" "gh api repos/\$REPO/issues -f title='x y' -F body=@$x"
refuses "-R before the command" "gh -R finnmaguire1998/echea issue create -t 'x y' -F $x"
refuses "-R before the verb" "gh issue -R finnmaguire1998/echea create -t 'x y' -F $x"
refuses "capital letters" "gh issue comment 3 -R FinnMaguire1998/Echea -F $x"
refuses "a repository as an address" "gh issue comment 3 -R https://github.com/finnmaguire1998/echea.git/ -F $x"
refuses "a repository in a variable" "gh issue comment 3 --repo \"\$REPO\" -F $x"
refuses "a full address" "gh api https://api.github.com/repos/finnmaguire1998/echea/issues/3/comments -F body=@$x"
refuses "colons and a query" "gh api 'repos/:owner/:repo/issues/3/comments?x=1' -F body=@$x"
refuses "inside a substitution" "echo \"#\$(gh issue comment 3 -F $x)\""
refuses "a substitution in a setting" "out=\"\$($api/issues/3/comments -F body=@$x)\""
refuses "eval" "eval \"gh issue comment 3 -F $x\""
refuses "a heredoc given to bash" "bash <<'EOF'
gh issue comment 3 -F $x
EOF"
for wrapper in nohup 'timeout 60' xargs '!' '{' 'find . -exec'; do
  refuses "after $wrapper" "$wrapper gh issue comment 3 -F $x"
done
refuses "a GraphQL file" "gh api graphql -F query=@m.graphql"
refuses "closing with a comment" "gh issue close 3 --comment '$url'"
refuses "a review" "gh pr review 3 --comment --body '$url'"
refuses "a merge message" "gh pr merge 3 --squash --body '$url'"
refuses "a release" "$api/releases -f tag_name=v1 -f body='$url'"
refuses "a review through the API" "$api/pulls/3/reviews -f event=COMMENT -f body='$url'"
allows "code in single quotes" "gh issue comment 3 --body 'Run \`cargo test\` now'"
allows "a price in single quotes" "gh issue comment 3 --body 'Costs \$5'"
refuses "a variable in double quotes" "gh issue comment 3 --body \"\$TEXT\""
allows "an apostrophe in a comment" "ls # gh isn't needed"
allows "help" "gh issue create --help"

x='pr.md'
allows "a body edit with no title" "gh pr edit 3 --body-file $x"
allows "resolving a review thread" "gh api graphql -f query='mutation { resolveReviewThread(input:{threadId:\"x\"}) {thread{id}} }'"
allows "a merge keeping a sign-off" "gh pr merge 3 --squash --body 'Signed-off-by: Sam Jones <sam@mail.co.uk>'"
refuses "a merge message through the API" "gh api -X PUT repos/finnmaguire1998/echea/pulls/3/merge -f commit_message='$url'"
allows "after a redirected push" "git push -u origin x 2>&1 | tail -3 && gh pr create --title 'feat: swap two pads' --body-file pr.md"
refuses "joined review options" "gh pr review 3 -ab '$url'"
expect 2 "a merge through a GitHub tool" "$(jq -n --arg m "$url" '{tool_name:"mcp__github__merge_pull_request",tool_input:{owner:"finnmaguire1998",repo:"echea",commit_message:$m}}')"

refuses "merge with -sb" "gh pr merge 3 -sb '$url'"
refuses "merge with -sdb" "gh pr merge 3 -sdb '$url'"
refuses "review with -aF" "gh pr review 3 -aF link.md"
refuses "review with the text joined on" "gh pr review 3 -ab'$url'"
refuses "auto-merge with a message" "gh api graphql -f query='mutation { enablePullRequestAutoMerge(input:{commitBody:\"x\"}) {clientMutationId} }'"
refuses "dismissing a review" "gh api graphql -f query='mutation { dismissPullRequestReview(input:{message:\"x\"}) {clientMutationId} }'"

echo "$((count - failures)) of $count tests passed."
[ $failures -eq 0 ]
