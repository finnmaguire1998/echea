#!/usr/bin/env bash
# Reads the names of changed files, one on each line, and prints `false` if every
# one belongs to the website, which has its own check, and `true` otherwise.
# .github/workflows/check.yml builds the app only when this prints `true`.
set -euo pipefail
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
