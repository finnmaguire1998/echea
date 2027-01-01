#!/usr/bin/env bash
# Reads the names of changed files, one on each line, and prints `false` if every
# one belongs to the website, which has its own check, and `true` otherwise.
# .github/workflows/check.yml builds the app only when this prints `true`.
#
# `--mac <base> <head>` instead compares two commits, and prints `true` if the
# change needs the Mac job as well as the Linux one. A Mac-only fault this misses
# is caught on main, where both jobs always run.
set -euo pipefail
if [ "${1:-}" = --mac ]; then
  files=$(git diff --name-only --no-renames "$2" "$3")
  # Added and removed lines only, in any file.
  lines=$(git diff --no-renames --unified=0 "$2" "$3")
  mac=false
  while IFS= read -r file; do
    case $file in
      crates/fq-platform/* | crates/fq-window/* | Cargo.lock | Cargo.toml | */Cargo.toml | \
        rust-toolchain.toml | .cargo/* | scripts/check.sh | scripts/app-changed.sh | \
        .github/workflows/check.yml | packaging/macos/* | scripts/make-mac-app.sh | \
        scripts/test-make-mac-app.sh) mac=true ;;
    esac
  done <<<"$files"
  if grep -Eq '^[+-].*target_os' <<<"$lines"; then mac=true; fi
  echo $mac
  exit 0
fi
changed=false
seen=false
while IFS= read -r file; do
  if [ -z "$file" ]; then continue; fi
  seen=true
  case $file in
    website/* | scripts/check-website* | .github/workflows/website.yml) ;;
    *) changed=true ;;
  esac
done
if [ $seen = false ]; then changed=true; fi
echo $changed
