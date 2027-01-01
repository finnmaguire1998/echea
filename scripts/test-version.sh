#!/usr/bin/env bash
# Tests check-version.sh on made-up files.
set -euo pipefail
script=$(cd "$(dirname "$0")" && pwd)/check-version.sh
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail() { echo "FAILED: $1" >&2; exit 1; }

# <name> <wanted result> <version in Cargo.toml> <changelog>
try() {
  printf '[workspace.package]\nversion = "%s"\n\n[workspace.dependencies]\nserde = { version = "1.0.0" }\n' "$3" >"$work/Cargo.toml"
  printf '%b' "$4" >"$work/CHANGELOG.md"
  local got=0
  "$script" "$work" >/dev/null 2>&1 || got=1
  [ "$got" = "$2" ] || fail "$1"
}

try "matching versions pass" 0 1.2.3 '# Changelog\n\n## 1.2.3\n\n## 1.2.2\n'
try "words may follow the number" 0 1.2.3 '# Changelog\n\n## 1.2.3 (not yet released)\n'
try "a different version fails" 1 1.2.3 '# Changelog\n\n## 1.2.4\n\n## 1.2.3\n'
try "a longer number is a different one" 1 1.2.3 '# Changelog\n\n## 1.2.30\n'
try "a changelog with no version fails" 1 1.2.3 '# Changelog\n'
try "an unnumbered top heading fails" 1 1.2.3 '# Changelog\n\n## Unreleased\n\n## 1.2.3\n'
try "an ending such as -beta fails" 1 1.2.3-beta '# Changelog\n\n## 1.2.3-beta\n'
rm "$work/CHANGELOG.md"
if "$script" "$work" >/dev/null 2>&1; then fail "a missing changelog fails"; fi
echo "The version check's tests passed."

# A release is made of the version, so its tests run with these.
"$(dirname "$0")/test-release.sh"
