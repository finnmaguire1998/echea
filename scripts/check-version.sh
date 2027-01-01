#!/usr/bin/env bash
# Fails unless the app's version in Cargo.toml is the one at the top of the changelog.
#
# Usage: scripts/check-version.sh [<folder>]
set -euo pipefail
cd "${1:-$(dirname "$0")/..}"
fail() { echo "$1" >&2; exit 1; }

version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' Cargo.toml)
[ -n "$version" ] || fail "Cargo.toml has no version."
# macOS reads an app's version as plain numbers, so no endings such as -beta.
echo "$version" | grep -Eqx '[0-9]+\.[0-9]+\.[0-9]+' \
  || fail "The version in Cargo.toml must be three numbers, such as 1.2.3, not $version."
[ -f CHANGELOG.md ] || fail "There is no CHANGELOG.md."
top=$(sed -n '/^## /{s/^## //p;q;}' CHANGELOG.md)
[ "${top%% *}" = "$version" ] \
  || fail "Cargo.toml says version $version, but the top of CHANGELOG.md says \"$top\"."
