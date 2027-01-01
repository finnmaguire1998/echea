#!/usr/bin/env bash
# Tests app-changed.sh, which decides whether GitHub builds the app.
set -uo pipefail
script=$(cd "$(dirname "$0")" && pwd)/app-changed.sh
failures=0
says() { # <expected> <changed files...>
  local expected=$1 answer
  shift
  answer=$(printf '%s\n' "$@" | "$script")
  if [ "$answer" != "$expected" ]; then
    failures=$((failures + 1))
    echo "FAILED: $* gave '$answer', not '$expected'" >&2
  fi
}
says false website/src/pages/index.astro
says false website/package.json .github/workflows/website.yml scripts/check-website.sh scripts/check-website.test.sh
says true crates/fq-app/src/main.rs
says true website/README.md Cargo.lock
says true .github/workflows/check.yml
says true scripts/check.sh
says true docs/website/notes.md
# No list of files is no reason to skip the checks.
says true ''
if [ $failures -ne 0 ]; then exit 1; fi
echo "app-changed.sh knows a change to the website alone."
