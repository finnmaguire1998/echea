#!/usr/bin/env bash
# Tests the Claude hooks in temporary repositories, with pretend `gh` and `pgrep` commands.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)

# With no argument, runs every section side by side.
if [ $# -eq 0 ]; then
  pids=()
  for section in quiet merge ask checks record; do "$here/test.sh" "$section" & pids+=($!); done
  status=0
  for pid in "${pids[@]}"; do wait "$pid" || status=1; done
  "$here/test-post.sh" || status=1
  exit $status
fi
section=$1

tmp=$(cd "$(mktemp -d)" && pwd -P)
trap 'rm -rf "$tmp"' EXIT
# Git sets these when it runs a hook, and they would point the tests at the real repository.
unset GIT_DIR GIT_INDEX_FILE GIT_WORK_TREE
failures=0
count=0

pass() { count=$((count + 1)); }
fail() { count=$((count + 1)); failures=$((failures + 1)); echo "FAILED: $1" >&2; }

# Runs a hook as Claude Code does. Usage: hook <script> <folder> <command>
hook() {
  jq -n --arg cwd "$2" --arg command "$3" '{cwd: $cwd, tool_input: {command: $command}}' \
    | "$repo/.claude/hooks/$1" >"$tmp/out" 2>&1
}
allows() { # <name> <script> <folder> <command>
  hook "$2" "$3" "$4"
  local status=$?
  if [ $status -eq 0 ]; then pass; else fail "$1: expected it to be allowed, got $status: $(cat "$tmp/out")"; fi
}
refuses() { # <name> <script> <folder> <command> <text in the message>
  hook "$2" "$3" "$4"
  local status=$?
  # Claude Code only stops a command when a hook exits with 2.
  if [ $status -eq 2 ] && grep -qF -- "$5" "$tmp/out"; then pass
  else fail "$1: expected a refusal mentioning '$5', got $status: $(cat "$tmp/out")"; fi
}
runs() { # <name> <expected status> <text> <command...>
  local name=$1 expected=$2 text=$3
  shift 3
  "$@" >"$tmp/out" 2>&1
  local status=$?
  if [ $status -eq "$expected" ] && grep -qF -- "$text" "$tmp/out"; then pass
  else fail "$name: expected $expected mentioning '$text', got $status: $(cat "$tmp/out")"; fi
}

repo=$tmp/repo
other="$tmp/other tree"
mkdir -p "$repo/.claude/hooks" "$repo/scripts" "$tmp/bin" "$tmp/gh"
cp "$here"/*.sh "$here"/*.pl "$repo/.claude/hooks/"
cp "$root/scripts/quiet-mac.sh" "$repo/scripts/" 2>/dev/null
git -C "$repo" init -q -b main
git -C "$repo" add -A
git -C "$repo" -c user.name=Test -c user.email=test@example.com -c core.hooksPath=/dev/null commit -qm start
git -C "$repo" worktree add -q "$other" -b other
export PATH="$tmp/bin:$PATH"

# --- Quiet Mac ---
if [ "$section" = quiet ]; then

cat >"$tmp/bin/pgrep" <<'EOF'
#!/usr/bin/env bash
# Searches a pretend list of processes for the pattern, which is the last argument.
touch "$FAKE_BUSY"
sed -E 's/^[0-9]+ //' "$FAKE_BUSY" | grep -E -- "${!#}"
EOF
chmod +x "$tmp/bin/pgrep"
export FAKE_BUSY=$tmp/busy
quiet() { (cd "$1" && shift && scripts/quiet-mac.sh "$@"); }
reservation=$repo/.git/fq-quiet-mac

allows "no reservation" quiet-mac.sh "$other" "cargo test"
runs "status when free" 0 "not reserved" quiet "$repo" status
runs "minutes must be a number" 2 "Usage" quiet "$repo" start soon "timing"
runs "at most 60 minutes" 2 "60" quiet "$repo" start 61 "timing"
runs "a reason is needed" 2 "Usage" quiet "$repo" start 10
for process in "cargo test" "/Users/x/.cargo/bin/cargo build" "/x/bin/rustc --crate-name a" \
  "bash scripts/check.sh" "/bin/bash /x/scripts/check.sh"; do
  echo "123 $process" >"$FAKE_BUSY"
  runs "running already: $process" 1 "$process" quiet "$repo" start 10 "timing"
  if [ -e "$reservation" ]; then fail "a refused start left a reservation"; else pass; fi
done
# Stops `start` while it looks for builds.
echo "123 vim cargo.txt" >"$FAKE_BUSY"
mv "$tmp/bin/pgrep" "$tmp/pgrep"
printf '#!/bin/sh\nkill -TERM $PPID\nsleep 1\n' >"$tmp/bin/pgrep"
chmod +x "$tmp/bin/pgrep"
(cd "$repo" && exec scripts/quiet-mac.sh start 5 "interrupted") >/dev/null 2>&1
if [ -e "$reservation" ]; then fail "an interrupted start left a reservation"; else pass; fi
rm -f "$reservation"
# Kills `start` outright while it looks for builds, which it leaves running.
printf '#!/bin/sh\ntouch "$FAKE_BUSY.reached"\nexec sleep 5\n' >"$tmp/bin/pgrep"
(cd "$repo" && exec scripts/quiet-mac.sh start 5 "killed") >/dev/null 2>&1 &
killed=$!
for _ in $(seq 100); do [ -e "$FAKE_BUSY.reached" ] && break; sleep 0.1; done
if [ -e "$FAKE_BUSY.reached" ]; then pass; else fail "the start to be killed never looked for builds"; fi
kill -9 "$killed"
wait "$killed" 2>/dev/null
rm -f "$reservation" # as if it had expired
mv "$tmp/pgrep" "$tmp/bin/pgrep"
runs "start after another was killed" 0 "reserved" quiet "$other" start 5 "next"
runs "stop after another was killed" 0 "free" quiet "$other" stop
runs "minutes with a leading zero" 0 "10 more min" quiet "$repo" start 010 "timing"
runs "start" 0 "reserved" quiet "$repo" start 10 "timing for #10"
runs "status when reserved" 0 "timing for #10" quiet "$other" status
runs "someone else cannot start" 1 "timing for #10" quiet "$other" start 10 "mine"
runs "someone else cannot stop" 1 "timing for #10" quiet "$other" stop

for command in "cargo test" "cargo build --release" "cargo +nightly miri test" "cargo t" \
  ". ~/.cargo/env; cargo clippy" "PATH=x cargo run" "~/.cargo/bin/cargo bench" \
  "time cargo check" "caffeinate -i cargo test" "git status && cargo test" "(cargo test)" \
  "scripts/check.sh" "bash scripts/check.sh" "./scripts/check.sh > log 2>&1" \
  $'git status\ncargo test' \
  'RUSTFLAGS="-C target-cpu=native" cargo build' "V1=2 cargo test" "/usr/bin/time -l cargo test" \
  "timeout 600 cargo test" "command cargo test" "{ cargo test; }" "if x; then y; else cargo test; fi" \
  "while cargo test; do x; done" "bash -c 'cargo test'" 'bash -lc "cd /tmp; cargo test"' \
  $'cargo \\\n  test' "cargo --color always test" "cargo --config a.toml test" "cargo fix" \
  'echo "$(cargo test)"' 'echo `cargo test`' "cargo test 2>&1 | tail" "x=\$(cargo test)" \
  $'cat <<E\ntext\nE\ncargo test' "(cd $repo && git log -1); cargo test"; do
  refuses "another worktree: $command" quiet-mac.sh "$other" "$command" "timing for #10"
done
for command in "cargo fmt --all" "cargo tree" "cargo --version" "git commit -m 'run cargo test'" \
  "echo cargo test" "cat scripts/check.sh" "git log" "grep -n 'cargo build' notes.md" \
  $'git commit -m "x\n\ncargo test passes"' 'git commit -m "fix (cargo test was slow)"' \
  $'git commit -m "$(cat <<\'E\'\nscripts/check.sh passes; it\'s fine\ncargo test\nE\n)"' \
  $'python3 - <<\'E\'\ncargo test\nE' "git log # cargo test" "command -v cargo" 'echo $((1 + (2)))'; do
  allows "another worktree: $command" quiet-mac.sh "$other" "$command"
done
allows "the owner" quiet-mac.sh "$repo" "cargo test"
allows "the owner in a subfolder" quiet-mac.sh "$repo/scripts" "cargo test"
allows "cd to the owner" quiet-mac.sh "$other" "cd $repo && cargo test"
for command in 'cd "$(git rev-parse --show-toplevel)" && cargo test' "cd $repo 2>/dev/null && cargo test" \
  "cd -- scripts && cargo test" $'cd scripts # a note\ncargo test' "(cd /tmp && ls); cargo test"; do
  allows "the owner: $command" quiet-mac.sh "$repo" "$command"
done
allows "cd to the current folder" quiet-mac.sh "$repo" 'cd "$PWD" && cargo test'
refuses "pushd away" quiet-mac.sh "$repo" "pushd \"$other\"; cargo test" "timing"
refuses "cd beside the top folder" quiet-mac.sh "$repo" 'cd "$(git rev-parse --show-toplevel)/../x" && cargo test' "which folder"
allows "only checking a script" quiet-mac.sh "$other" "bash -n scripts/check.sh"
for command in "W=$repo; cd \$W && cargo test" "export W=$repo; cd \"\${W}/scripts\"; cargo test"; do
  allows "cd through a variable: $command" quiet-mac.sh "$other" "$command"
done
for command in "W=\"$other\"; cd \"\$W\" && cargo test" "W=$repo; for W in /tmp; do cd \$W; cargo test; done" \
  "(W=$repo); cd \$W; cargo test" "W=$repo true; cd \$W; cargo test"; do
  refuses "another folder through a variable: $command" quiet-mac.sh "$repo" "$command" "timing"
done
refuses "says when the folder is unclear" quiet-mac.sh "$repo" 'cd $SOMEWHERE && cargo test' "which folder"
refuses "cd away from the owner" quiet-mac.sh "$repo" "cd \"$other\" && cargo test" "timing for #10"
refuses "outside the repository" quiet-mac.sh "$tmp" "cargo test" "timing for #10"
refuses "an unknown folder" quiet-mac.sh "$repo" 'cd $SOMEWHERE && cargo test' "timing for #10"
echo "123 cargo run" >"$FAKE_BUSY"
runs "the owner can extend it while measuring" 0 "20 more min" quiet "$repo" start 20 "timing again"
runs "still reserved after extending" 0 "timing again" quiet "$other" status
: >"$FAKE_BUSY"
runs "stop" 0 "free" quiet "$repo" stop
allows "after stop" quiet-mac.sh "$other" "cargo test"
for _ in $(seq 40); do
  printf '%s\n%s\n%s\n' 1 "$repo" "old run" >"$reservation"
  (quiet "$repo" start 5 a >"$tmp/first" 2>&1; echo "status $?" >>"$tmp/first") &
  (quiet "$other" start 5 b >"$tmp/second" 2>&1; echo "status $?" >>"$tmp/second") &
  wait
  if [ "$(cat "$tmp/first" "$tmp/second" | grep '^status' | sort | tr -d '\n')" = "status 0status 1" ]; then pass
  else fail "two sessions starting at once, exactly one should succeed: $(cat "$tmp/first" "$tmp/second")"; fi
done
rm -f "$reservation"

printf '%s\n%s\n%s\n' "$(($(date +%s) - 1))" "$repo" "old run" >"$reservation"
allows "after it expires" quiet-mac.sh "$other" "cargo test"
runs "status after it expires" 0 "not reserved" quiet "$other" status
runs "start after another expires" 0 "reserved" quiet "$other" start 5 "new run"
runs "stop the new one" 0 "free" quiet "$other" stop
echo "nonsense" >"$reservation"
allows "a damaged reservation" quiet-mac.sh "$other" "cargo test"
rm -f "$reservation"

fi
# Answers `gh api <path>` from files in $FAKE_GH, and fails for anything it was not given.
cat >"$tmp/bin/gh" <<'EOF'
#!/usr/bin/env bash
[ "$1" = api ] || exit 1
shift
for arg in "$@"; do
  case $arg in
    */rules/branches/main) file=rules ;;
    */check-runs*) file=checks ;;
    */workflows/check.yml/runs*) file=mainruns ;;
    */pulls/7) file=pull ;;
    */pulls/7/files*) file=files ;;
    */issues/7/comments*) file=comments ;;
    */commits/*) file=commit ;;
    */compare/*) file=compare ;;
  esac
done
[ -n "${file:-}" ] && cat "$FAKE_GH/$file" 2>/dev/null
EOF
chmod +x "$tmp/bin/gh"
export FAKE_GH=$tmp/gh
# What GitHub says the rules for main are, with and without the app's check.
requires_app() {
  echo '[{"type":"required_status_checks","parameters":{"required_status_checks":[{"context":"Pull request text"},{"context":"App","integration_id":15368}]}}]' >"$FAKE_GH/rules"
}
not_required() {
  echo '[{"type":"required_status_checks","parameters":{"required_status_checks":[{"context":"Pull request text"}]}}]' >"$FAKE_GH/rules"
}

# --- Merge check ---
if [ "$section" = merge ]; then

sha=1111111111111111111111111111111111111111
old=2222222222222222222222222222222222222222
tree=3333333333333333333333333333333333333333
fit="Independent review: fit to merge"
realtime="Real-time review: no problems found"
comments() { # writes one comment by the owner for each argument
  jq -n '[$ARGS.positional[] | {body: ., author_association: "OWNER"}]' --args "$@" >"$FAKE_GH/comments"
}
good() {
  not_required
  echo "{\"state\":\"open\",\"head\":{\"sha\":\"$sha\"},\"base\":{\"ref\":\"main\"}}" >"$FAKE_GH/pull"
  echo '[{"filename":"crates/fq-ui/src/lib.rs"}]' >"$FAKE_GH/files"
  echo "{\"commit\":{\"tree\":{\"sha\":\"$tree\"}}}" >"$FAKE_GH/commit"
  printf '%s\n' "$old" "$tree" "$old" >"$repo/.git/fq-checked-trees"
  echo '{"behind_by":0}' >"$FAKE_GH/compare"
  comments "**$fit** ($sha)"
}
pin="--match-head-commit $sha"
merge="gh pr merge 7 --merge $pin"
put=repos/a/b/pulls/7/merge

good
allows "a complete pull request" require-review.sh "$repo" "$merge"
allows "given as a link" require-review.sh "$repo" "gh pr merge https://github.com/a/b/pull/7 --merge $pin"
allows "number after the flags" require-review.sh "$repo" "gh pr merge --merge $pin 7"
allows "numbers in other flags" require-review.sh "$repo" "gh pr merge --body 'Closes 74' --subject 'x (#8)' $pin 7"
allows "over two lines" require-review.sh "$repo" $'gh pr merge \\\n 7 '"$pin"
allows "through the API" require-review.sh "$repo" "gh api -X PUT $put -f sha=$sha"
jq -n --arg command "$merge" '{cwd: "/", tool_input: {command: $command}}' >"$tmp/input"
if "$other/.claude/hooks/require-review.sh" <"$tmp/input" >"$tmp/out" 2>&1; then pass
else fail "checked in another worktree: $(cat "$tmp/out")"; fi
refuses "no commit given" require-review.sh "$repo" "gh pr merge 7 --merge" "$pin"
refuses "another commit given" require-review.sh "$repo" "gh pr merge 7 --match-head-commit $old" "$pin"
refuses "no commit given to the API" require-review.sh "$repo" "gh api -X PUT $put" "sha=$sha"
refuses "no number" require-review.sh "$repo" "gh pr merge --merge" "number"
refuses "a branch name" require-review.sh "$repo" "gh pr merge my-branch --merge" "number"
refuses "a number the hook cannot see" require-review.sh "$repo" 'gh api -X PUT repos/a/b/pulls/$n/merge' "number"
allows "a number in a variable" require-review.sh "$repo" "n=7; sha=$sha; gh pr merge \$n --match-head-commit \$sha"
refuses "two merges at once" require-review.sh "$repo" "$merge && gh pr merge 8" "one at a time"

echo "$old" >"$repo/.git/fq-checked-trees"
for command in "gh pr view 7" "git commit -m 'explain gh pr merge'" "gh api $put" \
  $'git commit -m "docs: hooks\n\ngh pr merge now needs a review"' \
  $'gh pr comment 7 --body "$(cat <<\'E\'\ngh pr merge is refused\nE\n)"'; do
  allows "not a merge: $command" require-review.sh "$repo" "$command"
done
for command in "$merge" "git fetch && $merge" "until $merge; do sleep 1; done" "{ $merge; }" \
  "timeout 60 $merge" "timeout -s KILL 60 $merge" "env -u GH_TOKEN $merge" "sh -c '$merge'" \
  "bash -euo pipefail -c '$merge'" "bash -o pipefail -c '$merge'" "gh pr -R a/b merge 7 $pin" "GH_TOKEN=\"\$(gh auth token)\" $merge" \
  "gh -R a/b pr merge 7 $pin" "/opt/homebrew/bin/$merge" "gh api -X PUT $put -f sha=$sha" \
  "gh api -XPUT $put -f sha=$sha" $'gh api -X PUT \\\n '"$put -f sha=$sha" \
  "gh api --method=PUT $put -f sha=$sha" "gh api $put -f commit_title='x (#7)' -f sha=$sha -X PUT"; do
  refuses "not checked: $command" require-review.sh "$repo" "$command" "check.sh"
done
mkdir -p "$tmp/no-jq"
printf '#!/bin/sh\nexit 127\n' >"$tmp/no-jq/jq"
chmod +x "$tmp/no-jq/jq"
jq -n --arg command "$merge" '{cwd: "/", tool_input: {command: $command}}' >"$tmp/input"
(PATH="$tmp/no-jq:$PATH" "$repo/.claude/hooks/require-review.sh" <"$tmp/input" >/dev/null 2>&1)
if [ $? -eq 2 ]; then pass; else fail "a broken jq must refuse the merge"; fi
rm "$repo/.git/fq-checked-trees"
refuses "nothing was ever checked" require-review.sh "$repo" "$merge" "check.sh"
echo "x$tree" >"$repo/.git/fq-checked-trees"
refuses "a record that only contains the files' name" require-review.sh "$repo" "$merge" "check.sh"
good
echo '{"behind_by":2}' >"$FAKE_GH/compare"
refuses "behind main" require-review.sh "$repo" "$merge" "main"
good
comments
refuses "no review" require-review.sh "$repo" "$merge" "$fit"
comments "$fit ($old)"
refuses "review of an older commit" require-review.sh "$repo" "$merge" "$fit"
comments "$fit ($old)"$'\n'"Then $sha was pushed"
refuses "review of an older commit that mentions the new one" require-review.sh "$repo" "$merge" "$fit"
comments "$fit ($sha)" "The earlier review follows"$'\n'"## Independent review: not yet ($old)"$'\n'"$sha answers it"
allows "an answered review of an older commit" require-review.sh "$repo" "$merge"
comments "\`$fit ($sha)\`"
allows "a verdict shown as code" require-review.sh "$repo" "$merge"
allows "turning off auto-merge" require-review.sh "$repo" "gh pr merge 7 --disable-auto"
comments "$fit ($old)" "Pushed $sha"
refuses "commit named in another comment" require-review.sh "$repo" "$merge" "$fit"
comments "Independent review: not yet ($sha)"
refuses "review says not yet" require-review.sh "$repo" "$merge" "$fit"
comments "Once fixed, this can say \"$fit\" ($sha)"
refuses "verdict only quoted" require-review.sh "$repo" "$merge" "$fit"
jq -n --arg b "$fit ($sha)" '[{body: $b, author_association: "NONE"}]' >"$FAKE_GH/comments"
refuses "review by a stranger" require-review.sh "$repo" "$merge" "$fit"
comments "$fit ($sha)" "Independent review: not yet ($sha)"
refuses "a later review of the same commit says not yet" require-review.sh "$repo" "$merge" "$fit"
good
echo '[{"filename":"crates/fq-engine/src/lib.rs"}]' >"$FAKE_GH/files"
refuses "no audio review" require-review.sh "$repo" "$merge" "$realtime"
comments "$fit ($sha)" "$realtime ($sha)"
allows "with an audio review" require-review.sh "$repo" "$merge"
comments "$fit ($sha)" "$realtime ($sha)" "Real-time review: problems found ($sha)"
refuses "a later audio review finds problems" require-review.sh "$repo" "$merge" "$realtime"
comments "$fit ($sha)"
echo '[{"filename":"docs/a.rs","previous_filename":"crates/fq-engine/src/a.rs"}]' >"$FAKE_GH/files"
refuses "a file moved out of an audio crate" require-review.sh "$repo" "$merge" "$realtime"
jq -n '[range(3000) | {filename: "crates/fq-engine/src/file\(.).rs"}]' >"$FAKE_GH/files"
refuses "thousands of audio files" require-review.sh "$repo" "$merge" "$realtime"
for file in pull files commit compare comments; do
  good
  rm "$FAKE_GH/$file"
  refuses "GitHub gives no $file" require-review.sh "$repo" "$merge" "GitHub"
done
good
rm "$FAKE_GH/rules"
refuses "GitHub gives no rules" require-review.sh "$repo" "$merge" "GitHub"

# Once main requires the app's check, GitHub's run counts instead of one on a Mac.
checks() { # <status> <conclusion> [commit] [app]
  jq -n --arg status "$1" --argjson conclusion "$2" --arg sha "${3:-$sha}" --arg app "${4:-github-actions}" \
    '{check_runs: [{name: "App", head_sha: $sha, status: $status, conclusion: $conclusion, started_at: "2027-01-01T10:00:00Z", app: {slug: $app}}]}' >"$FAKE_GH/checks"
}
main_runs() { # <conclusions, newest first>
  jq -n '{workflow_runs: [$ARGS.positional[] | {conclusion: .}]}' --args "$@" >"$FAKE_GH/mainruns"
}
passed() {
  good
  requires_app
  rm "$repo/.git/fq-checked-trees"
  echo '{"behind_by":3}' >"$FAKE_GH/compare"
  checks completed '"success"'
  main_runs success
}
passed
allows "GitHub's check passed, behind main, with no run on a Mac" require-review.sh "$repo" "$merge"
passed; echo '{"check_runs":[]}' >"$FAKE_GH/checks"
refuses "no app check" require-review.sh "$repo" "$merge" "has not run"
passed; checks in_progress null
refuses "app check running" require-review.sh "$repo" "$merge" "still running"
passed; checks completed '"failure"'
refuses "app check failed" require-review.sh "$repo" "$merge" "did not pass"
passed; checks completed '"skipped"'
refuses "app check skipped" require-review.sh "$repo" "$merge" "did not pass"
passed; checks completed '"success"' "$old"
refuses "app check of another commit" require-review.sh "$repo" "$merge" "has not run"
passed; checks completed '"success"' "$sha" other-app
refuses "app check from something else" require-review.sh "$repo" "$merge" "has not run"
passed; comments
refuses "no review, with a passing app check" require-review.sh "$repo" "$merge" "$fit"
passed; main_runs failure success
refuses "main is failing" require-review.sh "$repo" "$merge" "main has failed"
passed; main_runs startup_failure success
refuses "the check on main could not start" require-review.sh "$repo" "$merge" "main has failed"
passed; main_runs cancelled failure
refuses "main failed before a cancelled run" require-review.sh "$repo" "$merge" "main has failed"
passed; main_runs cancelled success failure
allows "main has been mended" require-review.sh "$repo" "$merge"
passed; main_runs failure
jq --arg body $'Closes #3\r\nMends main\r\n' '.body = $body' "$FAKE_GH/pull" >"$tmp/pull" && cp "$tmp/pull" "$FAKE_GH/pull"
allows "a change that mends main" require-review.sh "$repo" "$merge"
for file in checks mainruns; do
  passed
  rm "$FAKE_GH/$file"
  refuses "GitHub gives no $file" require-review.sh "$repo" "$merge" "GitHub"
done

fi
# --- Asking before a merge ---
if [ "$section" = ask ]; then

# The hook must answer with a prompt, not merely refuse or stay silent.
asks() { # <name> <command>
  hook ask-merge.sh "$repo" "$2"
  local status=$?
  if [ $status -eq 0 ] && [ "$(jq -r '.hookSpecificOutput.permissionDecision' "$tmp/out" 2>/dev/null)" = ask ]; then pass
  else fail "$1: expected a prompt, got $status: $(cat "$tmp/out")"; fi
}
quiet() { # <name> <command>
  hook ask-merge.sh "$repo" "$2"
  local status=$?
  if [ $status -eq 0 ] && [ ! -s "$tmp/out" ]; then pass
  else fail "$1: expected no prompt, got $status: $(cat "$tmp/out")"; fi
}
tool() { # <expected: ask|quiet> <tool name>
  jq -n --arg tool "$2" '{cwd: "/", tool_name: $tool, tool_input: {}}' | "$repo/.claude/hooks/ask-merge.sh" >"$tmp/out" 2>&1
  local status=$? answer=quiet
  if [ -s "$tmp/out" ]; then answer=$(jq -r '.hookSpecificOutput.permissionDecision' "$tmp/out" 2>/dev/null); fi
  if [ $status -eq 0 ] && [ "$answer" = "$1" ]; then pass
  else fail "tool $2: expected $1, got $status: $(cat "$tmp/out")"; fi
}
pull=repos/a/b/pulls/7
not_required
for command in "gh pr merge 7" "gh pr merge" "gh pr -R a/b merge 7" "gh -R a/b pr merge 7 --auto" \
  "git fetch && gh pr merge 7 --squash" "sh -c 'gh pr merge 7'" "GH_TOKEN=x timeout 60 gh pr merge 7" \
  'url=$(gh pr merge 7)' "gh api -X PUT $pull/merge" "gh api -XPUT $pull/merge" "gh api --method=put $pull/merge" \
  "gh api $pull/merge -f sha=abc -X PUT" 'gh api -X PUT repos/a/b/pulls/$n/merge' "gh api $pull/merge -f merge_method=squash" \
  'gh api -X PUT "$url"' "gh api repos/a/b/merges -f base=main -f head=x" "gh api -X PUT $pull/ccr/auto_merge" \
  "gh api -X PATCH repos/a/b/git/refs/heads/main -f sha=abc" \
  "gh api graphql -f query='mutation { mergePullRequest(input: {}) { clientMutationId } }'" \
  "gh api graphql -f query='mutation { enablePullRequestAutoMerge(input: {}) { clientMutationId } }'" \
  "gh api graphql -F query=@m.graphql" \
  "curl -X PUT https://api.github.com/$pull/merge" \
  "gh api -X PUT '$pull/merge?merge_method=squash'" "gh api -X PUT $pull/merge/" \
  "gh api graphql -fquery='mutation { mergePullRequest(input: {}) { clientMutationId } }'" \
  "gh api -iXPUT $pull/merge" $'bash <<E\ngh pr merge 7\nE' $'sh -s <<\'E\'\ngh api -X PUT repos/a/b/pulls/7/merge\nE' \
  'curl -X PUT "$url"' "curl -XPUT 'https://api.github.com/$pull/merge?x=1'" 'curl -X PUT "$api/pulls/7/merge"' \
  "curl https://api.github.com/graphql -d '{\"query\":\"mutation { mergePullRequest }\"}'" \
  "find . -maxdepth 0 -exec gh pr merge 7 \\;" '$(which gh) pr merge 7' "echo 7 | xargs gh pr merge"; do
  asks "$command" "$command"
done
for command in "gh pr view 7" "gh pr view 7 --json mergeable" "git merge origin/main" "git commit -m 'explain gh pr merge'" \
  "gh api $pull/merge" "gh api $pull" "gh api -X POST repos/a/b/issues/7/comments -f body=merge" \
  "gh api graphql -f query='{ viewer { login } }'" "echo gh pr merge" "gh pr merge --help" \
  $'git commit -m "x\n\ngh pr merge now asks"' "gh api '$pull/files?per_page=100'" "curl -s https://api.github.com/$pull" \
  $'cat > notes <<E\ngh pr merge 7\nE' "find . -name merge"; do
  quiet "$command" "$command"
done
for name in mcp__github__merge_pull_request mcp__github__enable_pr_auto_merge mcp__Linear__MergePullRequest \
  mcp__Linear__EnablePullRequestAutoMerge; do
  tool ask "$name"
done
for name in mcp__github__get_pull_request mcp__Linear__MergeIssueLabels; do tool quiet "$name"; done
rm "$FAKE_GH/rules"
asks "the rules for main cannot be read" "gh pr merge 7"
# Once main requires the app's check there is no prompt, and only a merge that
# require-review.sh can check is let through.
requires_app
for command in "gh pr merge 7" "gh -R a/b pr merge 7 --squash" "sh -c 'gh pr merge 7'" \
  "gh api -X PUT $pull/merge" "gh api -XPUT $pull/merge -f sha=abc" "gh api --method=PUT $pull/merge"; do
  quiet "checked elsewhere: $command" "$command"
done
for command in "gh pr merge 7 --auto" "gh api -iXPUT $pull/merge" "gh api $pull/merge -f merge_method=squash" \
  "gh api -X PUT $pull/merge/" "gh api repos/a/b/merges -f base=main -f head=x" "gh api -X PUT $pull/ccr/auto_merge" \
  "gh api graphql -F query=@m.graphql" "curl -X PUT https://api.github.com/$pull/merge" \
  $'bash <<E\ngh pr merge 7\nE' "find . -maxdepth 0 -exec gh pr merge 7 \\;" '$(which gh) pr merge 7' \
  "echo 7 | xargs gh pr merge" "gh pr merge 7 && echo 8 | xargs gh pr merge"; do
  refuses "cannot be checked: $command" ask-merge.sh "$repo" "$command" "cannot be checked"
done
jq -n '{cwd: "/", tool_name: "mcp__github__merge_pull_request", tool_input: {}}' \
  | "$repo/.claude/hooks/ask-merge.sh" >"$tmp/out" 2>&1
if [ $? -eq 2 ]; then pass; else fail "a merge tool must be refused once the check is required"; fi
for command in "gh pr view 7" "git merge origin/main"; do quiet "$command" "$command"; done
not_required
jq -n '{cwd: "/", tool_input: {command: "gh pr merge 7"}}' >"$tmp/input"
mkdir -p "$tmp/no-jq"
printf '#!/bin/sh\nexit 127\n' >"$tmp/no-jq/jq"
chmod +x "$tmp/no-jq/jq"
(PATH="$tmp/no-jq:$PATH" "$repo/.claude/hooks/ask-merge.sh" <"$tmp/input" >/dev/null 2>&1)
if [ $? -eq 2 ]; then pass; else fail "a broken jq must refuse the merge"; fi
# The prompt only shows if Claude Code runs the hook for shell commands and for GitHub tools.
matcher=$(jq -r '.hooks.PreToolUse[] | select([.hooks[].command] | any(endswith("ask-merge.sh\""))) | .matcher' "$root/.claude/settings.json")
for name in Bash mcp__github__merge_pull_request mcp__Linear__EnablePullRequestAutoMerge; do
  if [ -n "$matcher" ] && grep -qE "^($matcher)$" <<<"$name"; then pass; else fail "settings.json does not run ask-merge.sh for $name"; fi
done

fi
# --- Checks before a pull request ---
if [ "$section" = checks ]; then

# A pretend GitHub, which gives $FAKE_RULES as the rules for main, or does not answer.
printf '#!/bin/sh\n[ -n "$FAKE_RULES" ] && printf "%%s" "$FAKE_RULES"\n' >"$tmp/bin/gh"
chmod +x "$tmp/bin/gh"
rules() { printf '[{"type":"required_status_checks","parameters":{"required_status_checks":[{"context":"%s"}]}}]' "$1"; }

# Where GitHub requires App, it runs the checks itself before anything merges.
export FAKE_RULES
FAKE_RULES=$(rules App)
allows "GitHub runs the checks" require-checks.sh "$repo" "gh pr create --fill"
refuses "an unknown folder, though GitHub runs the checks" require-checks.sh "$repo" 'cd $X && gh pr create' "which folder"
FAKE_RULES=$(rules "Pull request text")
refuses "GitHub requires another check only" require-checks.sh "$repo" "gh pr create --fill" "has not passed"
FAKE_RULES='{"message":"Not Found"}'
refuses "GitHub gives no rules" require-checks.sh "$repo" "gh pr create --fill" "has not passed"
FAKE_RULES=

refuses "checks not run" require-checks.sh "$repo" "gh pr create --fill" "has not passed"
git -C "$repo" rev-parse 'HEAD^{tree}' >"$repo/.git/fq-checked-tree"
allows "checks passed" require-checks.sh "$repo" "gh pr create --fill"
allows "cd to a checked worktree" require-checks.sh "$other" "cd $repo && gh pr create --fill"
refuses "cd to an unchecked worktree" require-checks.sh "$repo" "cd \"$other\" && gh pr create" "has not passed"
refuses "cd to an unknown folder" require-checks.sh "$repo" 'cd $X && gh pr create' "which folder"
for command in "echo gh pr create" "gh pr view 7" "git switch --create new" \
  $'git commit -m "x\n\ngh pr create is refused"' $'cat > notes <<\'E\'\ncd "$x" && gh pr create\nE'; do
  allows "not creating one: $command" require-checks.sh "$other" "$command"
done
jq -n --arg cwd "$tmp" '{cwd: $cwd, tool_input: {command: "gh pr create"}}' >"$tmp/input"
"$repo/.claude/hooks/require-checks.sh" <"$tmp/input" >/dev/null 2>&1
if [ $? -eq 2 ]; then pass; else fail "outside a repository, creating a pull request must be refused"; fi
for command in "gh --repo=a/b pr create" "gh pr -R a/b create" "bash -euo pipefail -c 'gh pr create'" "gh pr new" "url=\$(gh pr create --fill)" "if gh pr create; then x; fi" "gh -R a/b pr create"; do
  refuses "creating one: $command" require-checks.sh "$other" "$command" "has not passed"
done

fi
# --- What scripts/check.sh records ---
if [ "$section" = record ]; then

# The real script, with pretend tools, in a repository of its own.
cp "$root/scripts/check.sh" "$repo/scripts/"
printf '#!/bin/sh\n' >"$repo/.claude/hooks/test.sh"
printf '#!/bin/sh\n' >"$repo/scripts/test-board.sh"
printf '#!/bin/sh\n' >"$repo/scripts/test-miri.sh"
printf '#!/bin/sh\n' >"$repo/scripts/test-check.sh"
printf '#!/bin/sh\n' >"$repo/scripts/test-app-changed.sh"
printf '#!/bin/sh\n' >"$repo/scripts/test-make-mac-app.sh"
for stub in test-version.sh check-version.sh test-licences.sh licences.py; do
  printf '#!/bin/sh\n' >"$repo/scripts/$stub"
  chmod +x "$repo/scripts/$stub"
done
chmod +x "$repo/scripts"/test-*.sh
echo one >"$repo/file"
git -C "$repo" add -A
git -C "$repo" -c user.name=Test -c user.email=test@example.com -c core.hooksPath=/dev/null commit -qm files
printf '#!/bin/sh\n[ "$1" != test ] || eval "$FAKE_TEST"\n' >"$tmp/bin/cargo"
printf '#!/bin/sh\necho "$FAKE_SYSTEM"\n' >"$tmp/bin/uname"
chmod +x "$tmp/bin"/*
list=$repo/.git/fq-checked-trees
export FAKE_SYSTEM=Darwin FAKE_TEST=
start() { rm -f "$list" "$repo/.git/fq-checked-tree"; }
nothing_listed() { # <name>
  if [ -e "$list" ] || [ -e "$repo/.git/fq-checked-tree" ]; then fail "$1: a pass was recorded"; else pass; fi
}

start
runs "a pass" 0 "All checks passed" "$repo/scripts/check.sh"
if [ "$(cat "$list" 2>/dev/null)" = "$(git -C "$repo" rev-parse 'HEAD^{tree}')" ]; then pass; else fail "a pass must list the committed files"; fi

start
FAKE_TEST="exit 1" runs "a failed test" 1 "Some checks failed" "$repo/scripts/check.sh"
nothing_listed "a failed test"

start
FAKE_TEST="echo changed >'$repo/file'" runs "files changed during the run" 0 "run the checks again" "$repo/scripts/check.sh"
nothing_listed "files changed during the run"
echo one >"$repo/file"

start
FAKE_SYSTEM=Linux runs "a pass on Linux" 0 "All checks passed" "$repo/scripts/check.sh"
if [ -e "$list" ]; then fail "a pass on Linux must not be listed"; else pass; fi

# Git can't read these, so nobody can say which files were tested.
start
# A filter that must work and always fails stops git reading the file. Taking away
# the permission to read it would not stop an administrator, as in a cloud session.
echo secret >"$repo/unreadable"
echo 'unreadable filter=refuse' >"$repo/.git/info/attributes"
git -C "$repo" config filter.refuse.clean false
git -C "$repo" config filter.refuse.required true
runs "a file git cannot read" 1 "which files" "$repo/scripts/check.sh"
nothing_listed "a file git cannot read"
rm -f "$repo/unreadable" "$repo/.git/info/attributes"

start
git init -q "$repo/empty"
runs "an empty repository inside this one" 1 "which files" "$repo/scripts/check.sh"
nothing_listed "an empty repository inside this one"
rm -rf "$repo/empty"

fi
if [ $failures -gt 0 ]; then echo "$failures of $count hook tests failed ($section)." >&2; exit 1; fi
echo "All $count hook tests passed ($section)."
