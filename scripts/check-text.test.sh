#!/usr/bin/env bash
# Tests scripts/check-text.sh.
# The banned examples are put together from pieces, so that this file does not
# itself hold a key, an address or a link that a scan would report.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
check="$here/check-text.sh"
fixtures="$here/fixtures"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
failures=0
count=0

# Usage: passes <name> <arguments for the script...>, with the text on standard input.
passes() {
  local name=$1
  shift
  count=$((count + 1))
  if ! "$check" "$@" >"$tmp/out" 2>&1; then
    failures=$((failures + 1))
    echo "FAILED: $name: expected a pass, got:" >&2
    cat "$tmp/out" >&2
  fi
}

# Usage: fails <name> <text expected in the report> <arguments...>
fails() {
  local name=$1 expected=$2 status
  shift 2
  count=$((count + 1))
  "$check" "$@" >"$tmp/out" 2>&1
  status=$?
  if [ $status -ne 1 ] || ! grep -qiF -- "$expected" "$tmp/out"; then
    failures=$((failures + 1))
    echo "FAILED: $name: expected a failure mentioning '$expected', got $status:" >&2
    cat "$tmp/out" >&2
  fi
}

task=$(cat "$fixtures/task.md")
bug=$(cat "$fixtures/bug.md")
title='Colour and move drum pads from the keyboard'

passes "the example task" ticket --title "$title" <<<"$task"
passes "the example task with its labels" ticket --title "$title" --need-size --label 'size: S' --label drums <<<"$task"
passes "the example bug" ticket --title 'The tempo box keeps an old number' --label bug <<<"$bug"

# Each section missing, then empty.
for section in Summary 'Why it matters' 'Current behaviour' 'Expected behaviour' Scope 'Where to look' 'Acceptance criteria' 'How to test'; do
  fails "task without $section" "missing section: $section" ticket --title "$title" \
    <<<"$(awk -v h="### $section" '$0 == h { skip = 1; next } /^### / { skip = 0 } !skip' <<<"$task")"
  fails "task with empty $section" "empty section: $section" ticket --title "$title" \
    <<<"$(awk -v h="### $section" '$0 == h { print; print ""; print "_No response_"; print ""; skip = 1; next } /^### / { skip = 0 } !skip' <<<"$task")"
done
for section in 'Steps to reproduce' 'App version' 'macOS version' 'Mac model' 'Expected behaviour' 'How to test'; do
  fails "bug without $section" "missing section: $section" ticket --title 'The tempo box keeps an old number' --label bug \
    <<<"$(awk -v h="### $section" '$0 == h { skip = 1; next } /^### / { skip = 0 } !skip' <<<"$bug")"
done
passes "the optional section may be absent" ticket --title "$title" \
  <<<"$(awk '$0 == "### Decisions and dependencies" { skip = 1; next } /^### / { skip = 0 } !skip' <<<"$task")"
fails "a section holding only a note" "empty section: Summary" ticket --title "$title" \
  <<<"${task/Let people change*keyboard./<!-- say what -->}"
fails "acceptance criteria that cannot be ticked" "checklist" ticket --title "$title" <<<"${task//- \[ \]/-}"
fails "no title" "title" ticket --title '' <<<"$task"
fails "no size label" "size" ticket --title "$title" --need-size --label drums <<<"$task"
fails "two size labels" "size" ticket --title "$title" --need-size --label 'size: S' --label 'size: M' <<<"$task"

# Banned text. Each is tried in a ticket, and reported with its line.
host='claude'
Host='Cla''ude'
banned() { # <name> <expected> <text>
  fails "$1" "$2" ticket --title "$title" <<<"$task"$'\n'"$3"
}
banned "a chat link" "Claude link" "See https://$host.ai/chat/abc."
banned "a page link" "Claude link" "https://$host.ai/artifact/abc"
banned "a session link" "Claude link" "https://$host.ai/code/session_abc"
banned "a link without https" "Claude link" "$host.ai/share/abc"
banned "a session line" "Claude link" "$Host-Session: abc"
banned "another repository of the owner" "another repository" "https://github.com/finnmaguire1998/other/issues/1"
banned "a short reference to another repository" "another repository" "finnmaguire1998/other#12"
banned "the private repository by description" "private repository" "Copied from the private repo."
banned "a quoted person" "quotes a person" "Finn said the pads should swap."
banned "a private message" "private message" "As agreed in a private message."
banned "a Mac path" "computer path" "It is in /Users/sam/Music."
banned "a Linux path" "computer path" "Logs are in /home/sam/logs."
banned "a Windows path" "computer path" 'C:\Users\sam\song'
banned "a named device" "device name" "Tried on Sam's MacBook."
banned "a network name" "device name" "Copied to studio-mini.local today."
banned "an email address" "email address" "Write to sam.jones@mail.co.uk."
banned "a GitHub key" "key" "ghp_$(printf 'a%.0s' {1..36})"
banned "a private key" "key" "-----BEGIN OPENSSH PRIVATE ""KEY-----"
banned "an API key" "key" "sk-ant-$(printf 'b%.0s' {1..40})"
banned "another product" "another product" "Make it work like Able""ton does."
banned "a second product" "another product" "As in Logic Pro."
banned "a security fault" "security fault" "This is a security hole."
banned "text hidden in a note" "Claude link" "<!-- https://$host.ai/chat/abc -->"
fails "banned text in the title" "title" ticket --title "As in Logic Pro" <<<"$task"

passes "ordinary words that look alike" ticket --title "$title" <<<"$task
The reason is logic: the audio thread reads a pad. Try a MacBook Air.
Use icon@2x.png, ~/.cargo/bin and git@github.com:finnmaguire1998/echea.git.
Write to someone@example.com. See finnmaguire1998/echea#3 and https://github.com/finnmaguire1998/echea/issues/3."

fails "the report names the line" "line 2" comment <<<$'Fine.\nSee /Users/sam/x.'
count=$((count + 1))
"$check" comment <<<"ghp_$(printf 'a%.0s' {1..36})" >"$tmp/out" 2>&1
if grep -q 'ghp_a' "$tmp/out"; then failures=$((failures + 1)); echo "FAILED: the report repeats a key" >&2; fi

# Commits.
sign='Signed-off-by: Sam Jones <sam.jones@mail.co.uk>'
passes "a commit" commit <<<"Add a swap action for drum pads

Pads can now change places.

$sign
Co-Authored-By: $Host <noreply@anthropic.com>"
passes "a merge commit needs no sign-off" commit --merge <<<"Merge branch 'main' into pads"
fails "a session line on a commit" "Claude link" commit <<<"Add a swap action

$sign
$Host-Session: https://$host.ai/code/session_abc"
fails "no sign-off" "Signed-off-by" commit <<<"Add a swap action"
fails "a one-word title" "title" commit <<<"wip

$sign"
fails "an address outside a sign-off" "email address" commit <<<"Add a swap action

Ask sam.jones@mail.co.uk.

$sign"

# Pull requests.
pr=$(cat "$fixtures/pull-request.md")
subject='feat: swap two drum pads (#12)'
passes "the example pull request" pr --title "$subject" <<<"$pr"
for section in Summary 'What changed' 'How it was tested' 'Not checked' Checklist; do
  fails "pull request without $section" "missing section: $section" pr --title "$subject" \
    <<<"$(awk -v h="## $section" '$0 == h { skip = 1; next } /^## / { skip = 0 } !skip' <<<"$pr")"
done
fails "an untouched template" "empty section: Summary" pr --title "$subject" <"$here/../.github/pull_request_template.md"
fails "an empty description" "description is empty" pr --title "$subject" <<<"<!-- nothing -->"
fails "a title without a kind" "kind of change" pr --title 'Swap two drum pads' <<<"$pr"
fails "a bad title alone" "kind of change" pr-title --title 'fix: wip'
passes "a good title alone" pr-title --title "$subject"
fails "no ticket" "no ticket" pr --title "$subject" <<<"${pr/Closes #12/}"
fails "a ticket only in a note" "no ticket" pr --title "$subject" <<<"${pr/Closes #12/<!-- Closes #12 -->}"
passes "a small document fix has no ticket" pr --title 'docs: mend a spelling mistake' <<<"${pr/Closes #12/}"
# GitHub's `App` check is what says whether the checks pass, so nobody has to tick that box.
passes "the checks left to GitHub" pr --title "$subject" <<<"${pr/\[x\] Checks/[ ] Checks}"
passes "the same with Windows line ends" pr --title "$subject" <<<"$(sed 's/\[x\] Checks/[ ] Checks/; s/$/\r/' <<<"$pr")"
fails "an unticked box" "checklist" pr --title "$subject" <<<"${pr/\[x\] Commits/[ ] Commits}"
fails "another box that only starts like it" "checklist" pr --title "$subject" <<<"${pr/\[x\] Checks pass/[ ] Checks pass on a Mac}"
passes "a draft may have one" pr --title "$subject" --draft <<<"${pr/\[x\] Commits/[ ] Commits}"
fails "a Claude link in a description" "Claude link" pr --title "$subject" <<<"$pr
https://$host.ai/code/session_abc"
count=$((count + 1))
if [ "$("$check" links <<<$'Closes #12\nPart of #3\n<!-- Closes #9 -->')" != $'12\n3' ]; then
  failures=$((failures + 1)); echo "FAILED: the linked tickets" >&2
fi

# Found in review.
fails "a ticket hidden in a note" "missing section: Summary" ticket --title "$title" <<<"<!--
$task
-->"
passes "a smaller heading inside a section" ticket --title "$title" \
  <<<"${task/'### Expected behaviour'/$'### Expected behaviour\n\n### With the keyboard'}"
fails "a shared page link" "Claude link" comment <<<"$host.site/artifacts/abc"
fails "a scratch path" "computer path" comment <<<"/tmp/$host-1000/x"
passes "bytes that are not UTF-8" comment <<<$'caf\xe9 au lait'
passes "a studio, and a person's project board" comment \
  <<<"Studio one of two. https://github.com/users/finnmaguire1998/projects/1"

passes "a short comment" comment <<<"Done."

# The scan for keys reads a diff, and only what it adds.
key="ghp_$(printf 'c%.0s' {1..36})"
passes "a diff that removes a key" keys <<<"-$key"
fails "a diff that adds a key" "key" keys <<<"+token = $key"

count=$((count + 1))
"$check" nonsense </dev/null >/dev/null 2>&1
if [ $? -ne 2 ]; then failures=$((failures + 1)); echo "FAILED: an unknown kind should be a usage error" >&2; fi

count=$((count + 1))
if [ "$("$check" links <<<'Closes #12, closes #13. Fix #17')" != $'12\n13\n17' ]; then
  failures=$((failures + 1)); echo "FAILED: every ticket that GitHub would close" >&2
fi
passes "a note's opening written as code" ticket --title "$title" <<<"${task/Let people/Write \`<!--\` to hide text. Let people}"

footer="_Generated by [Claude Code](https://$host.ai/code)_"
passes "the footer that the tools add" ticket --title "$title" <<<"$task

---
$footer"
passes "the footer on a description" pr --title "$subject" <<<"$pr

$footer"
fails "the footer with a session" "Claude link" comment <<<"_Generated by [Claude Code](https://$host.ai/code/session_abc)_"
fails "the footer's link on its own" "Claude link" comment <<<"See https://$host.ai/code"
fails "the footer on a commit" "Claude link" commit <<<"Add a swap action

$footer
$sign"
fails "a section holding only the footer" "empty section: How to test" ticket --title "$title" \
  <<<"$(awk '$0 == "### How to test" { print; skip = 1; next } /^### / { skip = 0 } !skip' <<<"$task")
$footer"

echo "$((count - failures)) of $count tests passed."
[ $failures -eq 0 ]
