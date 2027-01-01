#!/usr/bin/env bash
# Tests release.sh with made-up files and a pretend `gh`, so it releases nothing.
set -euo pipefail
script=$(cd "$(dirname "$0")" && pwd)/release.sh
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail() { echo "FAILED: $1" >&2; exit 1; }

# The pretend `gh` answers from these, and records what it would have made.
mkdir "$work/bin"
cat >"$work/bin/gh" <<'FAKE'
#!/bin/sh
case "$*" in
  *actions/workflows/check.yml/runs*) printf '%s\n' "$FAKE_RUN" ;;
  *matching-refs/tags/*) printf '%s\n' "$FAKE_TAGS" ;;
  *"releases?per_page"*) [ -z "${FAKE_BROKEN:-}" ] || exit 1; printf '%s\n' "$FAKE_RELEASES" ;;
  "release create"*) printf '%s\n' "$*" >>"$FAKE_LOG" ;;
  *) echo "unexpected: gh $*" >&2; exit 1 ;;
esac
FAKE
chmod +x "$work/bin/gh"
export PATH="$work/bin:$PATH" FAKE_LOG=$work/made

repo=$work/repo
mkdir -p "$repo/scripts"
cp "$script" "$repo/scripts/"
printf '[workspace.package]\nversion = "1.2.0"\n' >"$repo/Cargo.toml"
printf '%s\n' '# Changelog' '' '## 1.2.0 (not yet released)' '' 'New things.' '' '### Songs' '' \
  '- See [the list](docs/features.md), [a site](https://example.com/) and [below](#songs).' '' \
  '## 1.1.0' '' 'Old things.' >"$repo/CHANGELOG.md"
: >"$work/Echea-1.2.0.dmg"

# Runs the copy as the release workflow would, leaving its output in $said.
run() {
  status=0
  : >"$FAKE_LOG"
  said=$(GITHUB_REF=${REF-refs/heads/main} GITHUB_SHA=abc123 GITHUB_REPOSITORY=someone/echea \
    FAKE_RUN=${RUN-completed success} FAKE_TAGS=${TAGS-} FAKE_RELEASES=${RELEASES-v1.1.0} \
    "$repo/scripts/release.sh" "$@" 2>&1) || status=$?
}
passes() { run "${@:2}"; [ $status -eq 0 ] || fail "$1: $said"; }
refused() { run "${@:3}"; [ $status -ne 0 ] || fail "$1"; case $said in *"$2"*) ;; *) fail "$1, but said: $said" ;; esac; }

passes "main with a passing check is ready" check
REF=refs/heads/other refused "another branch is refused" "only from main" check
RUN='completed failure' refused "a failed check is refused" "has not passed" check
RUN='in_progress null' refused "a running check is refused" "still running" check
RUN='' refused "no check at all is refused" "no check" check

passes "the notes are that version's part of the changelog" notes
case $said in *"New things."*"### Songs"*) ;; *) fail "the notes lack the version's text: $said" ;; esac
case $said in *"Old things"* | *"## 1.2.0"*) fail "the notes hold more than that part: $said" ;; esac
case $said in *"(https://github.com/someone/echea/blob/v1.2.0/docs/features.md)"*) ;; *) fail "a link to a file would break: $said" ;; esac
case $said in *"(https://example.com/) and [below](#songs)"*) ;; *) fail "other links changed: $said" ;; esac

passes "a new version gets a draft" draft "$work/Echea-1.2.0.dmg"
made=$(cat "$FAKE_LOG")
case $made in "release create v1.2.0 $work/Echea-1.2.0.dmg --draft --target abc123 "*) ;; *) fail "not a draft of this commit: $made" ;; esac

RELEASES=$'v1.1.0\nv1.2.0' refused "a second release or draft is refused" "already has a release" draft "$work/Echea-1.2.0.dmg"
[ ! -s "$FAKE_LOG" ] || fail "something was made anyway"
TAGS=refs/tags/v1.2.0 refused "an existing tag is refused" "already a tag" draft "$work/Echea-1.2.0.dmg"
TAGS=refs/tags/v1.2.0-old passes "a longer tag is a different one" draft "$work/Echea-1.2.0.dmg"
FAKE_BROKEN=1 run draft "$work/Echea-1.2.0.dmg"
[ $status -ne 0 ] && [ ! -s "$FAKE_LOG" ] || fail "a draft was made without knowing what exists"
refused "a file for another version is refused" "Echea-1.2.0.dmg" draft "$work/Echea-9.9.9.dmg"
REF=refs/heads/other refused "a draft from another branch is refused" "only from main" draft "$work/Echea-1.2.0.dmg"

mkdir -p "$work/Echea.app/Contents/Resources"
refused "an app without both icons is refused" "light and dark" icons "$work/Echea.app"
echo icons >"$work/Echea.app/Contents/Resources/Assets.car"
passes "an app with both icons passes" icons "$work/Echea.app"

printf '# Changelog\n\n## 1.1.0\n\nOld.\n' >"$repo/CHANGELOG.md"
refused "a changelog without the version is refused" "no part for 1.2.0" check
printf '# Changelog\n\n## 1.2.0\n\n## 1.1.0\n\nOld.\n' >"$repo/CHANGELOG.md"
refused "an empty part is refused" "no part for 1.2.0" notes
echo "The release script's tests passed."
