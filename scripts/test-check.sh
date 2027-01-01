#!/usr/bin/env bash
# Tests what check.sh runs in full and as `check.sh mac`. It runs a copy in a small
# repository with a pretend `cargo`, so it builds and tests nothing.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/bin" "$tmp/repo/scripts" "$tmp/repo/.claude/hooks" "$tmp/repo/crates/fq-engine"
export PATH="$tmp/bin:$PATH" FAKE_LOG=$tmp/log
# Records what it is asked to do, and fails when the request holds $FAKE_FAIL.
cat >"$tmp/bin/cargo" <<'FAKE'
#!/bin/sh
echo "cargo $*" >>"$FAKE_LOG"
case "$*" in *"${FAKE_FAIL:-nothing fails}"*) exit 1 ;; esac
FAKE
chmod +x "$tmp/bin/cargo"
cp "$here/check.sh" "$tmp/repo/scripts/"
for stub in .claude/hooks/test.sh scripts/test-board.sh scripts/test-miri.sh scripts/test-check.sh \
  scripts/test-app-changed.sh scripts/test-make-mac-app.sh scripts/test-version.sh scripts/check-version.sh \
  scripts/test-licences.sh scripts/licences.py; do
  printf '#!/bin/sh\necho "%s" >>"$FAKE_LOG"\n' "$stub" >"$tmp/repo/$stub"
  chmod +x "$tmp/repo/$stub"
done
git -C "$tmp/repo" init -q
git -C "$tmp/repo" add --all
git -C "$tmp/repo" -c user.name=test -c user.email=test@example.com commit -qm start
record=$tmp/repo/.git/fq-checked-tree

failures=0
fail() { failures=$((failures + 1)); echo "FAILED: $1" >&2; }
# Runs the copy, leaving what it ran in $ran and its exit status in $status.
run() {
  : >"$FAKE_LOG"
  rm -f "$record"
  "$tmp/repo/scripts/check.sh" "$@" >"$tmp/out" 2>&1
  status=$?
  ran=$(cat "$FAKE_LOG")
}
has() { grep -qF -- "$1" <<<"$ran" || fail "$2 did not run: $1"; }
lacks() { if grep -qF -- "$1" <<<"$ran"; then fail "$2 ran: $1"; fi; }

everything='cargo test --workspace --locked --no-fail-fast'
others='cargo test --workspace --exclude fq-app --locked --no-fail-fast'
layout='cargo test -p fq-app --locked --no-fail-fast -- layout_tests export::tests midi::tests actions::tests windows::tests'
fetch='cargo fetch --locked'
both=(.claude/hooks/test.sh scripts/test-board.sh scripts/test-miri.sh scripts/test-check.sh
  scripts/test-app-changed.sh scripts/test-make-mac-app.sh scripts/test-version.sh scripts/check-version.sh
  scripts/test-licences.sh scripts/licences.py 'cargo fmt' "$fetch" 'cargo clippy')
linux_only=('cargo deny' 'cargo build')

run
[ $status -eq 0 ] || fail "a full run failed"
has "$everything" "a full run"
for step in "${both[@]}" "${linux_only[@]}"; do has "$step" "a full run"; done
[ -f "$record" ] || fail "a full run did not record that the checks passed"

run mac
[ $status -eq 0 ] || fail "the Mac checks failed"
has "$others" "mac"
has "$layout" "mac"
lacks "$everything" "mac"
for step in "${both[@]}"; do has "$step" "mac"; done
for step in "${linux_only[@]}"; do lacks "$step" "mac"; done
[ ! -f "$record" ] || fail "the Mac checks alone recorded that the checks passed"

FAKE_FAIL='--exclude fq-app' run mac
[ $status -ne 0 ] || fail "a failing test outside the app passed on a Mac"
FAKE_FAIL='layout_tests' run mac
[ $status -ne 0 ] || fail "a failing layout test passed on a Mac"

run everything
[ $status -eq 2 ] || fail "an unknown part was not refused"
[ -z "$ran" ] || fail "an unknown part ran something"

# Every test of the app that builds or behaves differently on a Mac must be one
# that `mac` runs, so that a new one cannot be left out of GitHub's Mac job.
app=$here/../crates/fq-app/src
chosen=$(sed -n 's/.*cargo test -p fq-app .* -- \([^&]*\) &.*/\1/p' "$here/check.sh")
for file in $(cd "$app" && grep -rlF 'target_os = "macos"' .); do
  grep -qF '#[test]' "$app/$file" || continue
  name=${file#./}
  name=${name%.rs}
  name=${name//\//::}
  covered=
  # A file's tests are in `name` itself or in `name::tests`.
  for filter in $chosen; do
    case $name in *"${filter%::tests}") covered=1 ;; esac
  done
  [ -n "$covered" ] || fail "crates/fq-app/src/$file has tests for a Mac that check.sh mac does not run"
done

if [ $failures -ne 0 ]; then
  echo "$failures checks of check.sh failed." >&2
  exit 1
fi
echo "check.sh runs what it should."
