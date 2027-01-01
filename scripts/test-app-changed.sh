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

# `--mac <base> <head>` says whether a change needs the Mac job, from a real diff.
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
git -C "$tmp" init -q
commit() { git -C "$tmp" add --all && git -C "$tmp" -c user.name=t -c user.email=t@example.com commit -qm "$1"; }
mkdir -p "$tmp/crates/fq-app/src"
printf 'fn a() {}\n#[cfg(target_os = "macos")]\nfn b() {}\n' >"$tmp/crates/fq-app/src/studio.rs"
commit start
mac() { # <expected> <name> <file> <text to add>
  local answer
  mkdir -p "$(dirname "$tmp/$3")"
  printf '%s\n' "$4" >>"$tmp/$3"
  commit "$2"
  answer=$(cd "$tmp" && "$script" --mac HEAD~1 HEAD </dev/null)
  if [ "$answer" != "$1" ]; then
    failures=$((failures + 1))
    echo "FAILED: $2 gave '$answer' for the Mac job, not '$1'" >&2
  fi
}
for file in crates/fq-platform/src/menu.rs crates/fq-window/src/lib.rs Cargo.lock Cargo.toml \
  crates/fq-app/Cargo.toml rust-toolchain.toml .cargo/config.toml scripts/check.sh \
  scripts/app-changed.sh .github/workflows/check.yml packaging/macos/Info.plist \
  scripts/make-mac-app.sh scripts/test-make-mac-app.sh; do
  mac true "a change to $file" "$file" changed
done
# The line already there that names a system is not one this change touches.
mac false "a screen change" crates/fq-app/src/studio.rs 'fn c() {}'
mac true "a new line for one system" crates/fq-app/src/studio.rs '#[cfg(not(target_os = "macos"))]'
mac true "a line naming target_os in any file" scripts/other.sh 'target_os'
mac false "a website change" website/src/a.astro changed
printf 'fn a() {}\n' >"$tmp/crates/fq-app/src/studio.rs"
mac true "a removed line for one system" crates/fq-app/src/studio.rs 'fn d() {}'
if (cd "$tmp" && "$script" --mac no-such-commit HEAD </dev/null >/dev/null 2>&1); then
  failures=$((failures + 1))
  echo "FAILED: a diff that cannot be read did not fail" >&2
fi

if [ $failures -ne 0 ]; then exit 1; fi
echo "app-changed.sh knows a change to the website alone, and one that needs a Mac."
