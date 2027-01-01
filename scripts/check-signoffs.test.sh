#!/usr/bin/env bash
# Tests check-signoffs.sh on a small repository made for the purpose.
set -euo pipefail
script=$(cd "$(dirname "$0")" && pwd)/check-signoffs.sh

repo=$(mktemp -d)
trap 'rm -rf "$repo"' EXIT
cd "$repo"
# Ignore the settings and hooks of whoever runs this.
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
export GIT_AUTHOR_NAME=Tester GIT_AUTHOR_EMAIL=tester@example.com
export GIT_COMMITTER_NAME=Tester GIT_COMMITTER_EMAIL=tester@example.com
commit() { git commit -q --allow-empty "$@"; }

git init -q -b main
commit -m "Old commit without a sign-off"
git tag base

git switch -q -c good
commit -s -m "Signed"
commit -s -m "Signed, with another line after it" --trailer "Co-Authored-By: A <a@example.com>"
git tag before-merge
git switch -q main
commit -m "Unsigned commit already on main"
git switch -q good
git merge -q --no-ff -m "Merge main, without a sign-off" main

git switch -q -c bad base
commit -m "Unsigned"
commit -s -m "Signed after an unsigned one"

git switch -q -c mention base
commit -m "Mentions it" -m "Signed-off-by: Tester <tester@example.com> is what we need." -m "The end."

# Enough lines after the sign-off to fill a pipe.
git switch -q -c long base
{
  printf 'Signed, with thousands of lines after it\n\nSigned-off-by: Tester <tester@example.com>\n'
  for i in $(seq 20000); do echo "Reviewed-by: Reviewer $i <reviewer$i@example.com>"; done
} >message
commit -F message

failures=0
expect() { # <pass|fail> <description> [<base> <head>]
  local result=pass
  "$script" "${@:3}" >output 2>&1 || result=fail
  if [ "$result" = "$1" ]; then
    echo "ok: $2"
  else
    echo "FAILED: $2 (expected $1, got $result)"
    cat output
    failures=$((failures + 1))
  fi
}

expect pass "every commit is signed off" base before-merge
expect pass "merge commits and commits already on main are left out" main good
expect pass "a sign-off has thousands of lines after it" base long
expect fail "one commit is not signed off" base bad
expect fail "the words appear in the message, but not as a sign-off" base mention
expect fail "the range does not exist" base missing

# With no range given, it checks what the current branch adds to origin/main.
git update-ref refs/remotes/origin/main main
git switch -q good
expect pass "no range is given, and the branch is signed off"
git switch -q bad
expect fail "no range is given, and the branch has an unsigned commit"

"$script" base bad >output 2>&1 || true
if grep -q "Unsigned" output && ! grep -q "Signed after" output; then
  echo "ok: only the unsigned commit is named"
else
  echo "FAILED: only the unsigned commit is named"
  cat output
  failures=$((failures + 1))
fi

exit $((failures > 0))
