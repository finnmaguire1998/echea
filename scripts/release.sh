#!/usr/bin/env bash
# The steps of a release that decide something. .github/workflows/release.yml runs
# them on GitHub, with `gh` signed in.
#
# Usage: scripts/release.sh check           whether main can be released now
#        scripts/release.sh notes           the notes for this version
#        scripts/release.sh icons <app>     whether the app has both its icons
#        scripts/release.sh draft <image>   save the disk image as a draft release
set -euo pipefail
fail() { echo "$1" >&2; exit 1; }
root=$(cd "$(dirname "$0")/.." && pwd)
version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' "$root/Cargo.toml")
[ -n "$version" ] || fail "Cargo.toml has no version."
tag=v$version

on_main() {
  [ "${GITHUB_REF:-}" = refs/heads/main ] || fail "A release is made only from main."
}

# The version's part of the changelog, with links to files made to work away from it.
notes() {
  local text
  text=$(awk -v version="$version" '
    /^## / { inside = ($2 == version); next }
    inside' "$root/CHANGELOG.md")
  [ -n "${text//[[:space:]]/}" ] || fail "CHANGELOG.md has no part for $version."
  sed -E "s@\]\(([^)#:]+(#[^)]*)?)\)@](https://github.com/$GITHUB_REPOSITORY/blob/$tag/\1)@g" <<<"$text"
}

case ${1:-} in
  check)
    on_main
    notes >/dev/null
    # The last time the app was checked on main. A change to the website alone is
    # not checked, so this may be an earlier commit.
    run=$(gh api "repos/$GITHUB_REPOSITORY/actions/workflows/check.yml/runs?branch=main&event=push&per_page=1" \
      --jq '.workflow_runs[] | "\(.status) \(.conclusion)"')
    case $run in
      'completed success') ;;
      '') fail "There is no check of the app on main." ;;
      completed*) fail "The latest check of the app on main has not passed." ;;
      *) fail "The latest check of the app on main is still running. Try again once it has finished." ;;
    esac
    echo "Version $version can be released."
    ;;
  notes) notes ;;
  icons)
    [ -s "${2:?which app?}/Contents/Resources/Assets.car" ] \
      || fail "The app has no light and dark icons, so it must not be published."
    ;;
  draft)
    on_main
    image=${2:?which disk image?}
    [ "${image##*/}" = "Echea-$version.dmg" ] && [ -f "$image" ] || fail "Expected the file Echea-$version.dmg."
    text=$(notes)
    # Only someone who may write can see drafts, so this cannot be checked earlier.
    releases=$(gh api --paginate "repos/$GITHUB_REPOSITORY/releases?per_page=100" --jq '.[].tag_name')
    ! grep -qxF "$tag" <<<"$releases" || fail "Version $version already has a release or a draft."
    tags=$(gh api "repos/$GITHUB_REPOSITORY/git/matching-refs/tags/$tag" --jq '.[].ref')
    ! grep -qxF "refs/tags/$tag" <<<"$tags" || fail "There is already a tag called $tag."
    gh release create "$tag" "$image" --draft --target "$GITHUB_SHA" --title "$tag" --notes "$text" \
      --repo "$GITHUB_REPOSITORY"
    ;;
  *) fail "Usage: scripts/release.sh check | notes | icons <app> | draft <image>" ;;
esac
