#!/usr/bin/env bash
# Builds Echea.app and a disk image to download, whose window has the app beside
# the Applications folder. Needs a Mac, and no Apple developer membership.
#
# Usage: scripts/make-mac-app.sh [--program <file>] [--out <folder>]
#   --program  pack this program instead of building the app
#   --out      where to put the app and disk image, instead of target/mac
set -euo pipefail
fail() { echo "$1" >&2; exit 1; }

program='' out=''
while [ $# -gt 0 ]; do
  [ $# -ge 2 ] || fail "Usage: scripts/make-mac-app.sh [--program <file>] [--out <folder>]"
  case $1 in
    --program) program=$(cd "$(dirname "$2")" && pwd)/$(basename "$2") ;;
    --out) mkdir -p "$2" && out=$(cd "$2" && pwd) ;;
    *) fail "Unknown option: $1" ;;
  esac
  shift 2
done
[ "$(uname)" = Darwin ] || fail "The Mac app can only be made on a Mac."

cd "$(dirname "$0")/.."
# Apps started before Rust was installed may not have it on their PATH.
command -v cargo >/dev/null || PATH="$HOME/.cargo/bin:$PATH"
if [ -z "$out" ]; then mkdir -p target/mac; out=$PWD/target/mac; fi
parts=packaging/macos

if [ -z "$program" ]; then
  # Programs keep the paths of the code they were made from, for error messages.
  # Shorten them, so that a download does not show the name of whoever built it.
  cargo_home=${CARGO_HOME:-$HOME/.cargo}
  sep=$'\x1f'
  CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=/home${sep}--remap-path-prefix=$cargo_home=/cargo${sep}--remap-path-prefix=$PWD=/echea" \
    cargo build --release --locked -p fq-app --target aarch64-apple-darwin --target-dir target
  program=target/aarch64-apple-darwin/release/echea
fi
[ "$(lipo -archs "$program")" = arm64 ] || fail "$program is not made for Apple silicon only."
# Packing goes on only if the search worked and found nothing, which is status 1.
found=0
LC_ALL=C grep -aF -- "$HOME" "$program" >/dev/null || found=$?
case $found in
  0) fail "$program contains the path of your home folder, so it must not be shared." ;;
  1) ;;
  *) fail "$program could not be searched for the path of your home folder." ;;
esac

version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' Cargo.toml)
[ -n "$version" ] || fail "Cargo.toml has no version."
# The oldest macOS that the program itself says it can run on.
oldest=$(vtool -show-build "$program" | awk '$1 == "minos" { print $2; exit }')
[ -n "$oldest" ] || fail "$program does not say which macOS it needs."

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
disk=$work/disk
app=$disk/Echea.app
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$program" "$app/Contents/MacOS/echea"
chmod 755 "$app/Contents/MacOS/echea"
cp "$parts/Echea.icns" LICENSE THIRD-PARTY-LICENCES.md "$app/Contents/Resources/"
plist=$app/Contents/Info.plist
cp "$parts/Info.plist" "$plist"
plutil -replace CFBundleShortVersionString -string "$version" "$plist"
plutil -replace CFBundleVersion -string "$version" "$plist"
plutil -replace LSMinimumSystemVersion -string "$oldest" "$plist"

# macOS 26 can show a light or a dark icon. Packing the pair takes `actool`, which comes
# with Xcode and not with the Command Line Tools. Older macOS always shows Echea.icns.
if xcrun --find actool >/dev/null 2>&1; then
  mkdir "$work/icon"
  xcrun actool "$PWD/$parts/Echea.icon" --compile "$work/icon" --app-icon Echea \
    --include-all-app-icons --platform macosx --target-device mac \
    --minimum-deployment-target 26.0 --output-format human-readable-text \
    --errors --warnings --output-partial-info-plist "$work/icon.plist"
  [ -s "$work/icon/Assets.car" ] || fail "The light and dark icons were not made."
  cp "$work/icon/Assets.car" "$app/Contents/Resources/"
  plutil -insert CFBundleIconName -string Echea "$plist"
else
  echo "Without Xcode, this copy has only the dark icon. Do not publish it." >&2
fi
xattr -cr "$app"

# A signature without a name. Apple silicon runs nothing unsigned. It has to cover the
# whole app, or macOS calls a downloaded copy damaged and offers no way to open it.
codesign --force --sign - "$app"
codesign --verify --strict --deep "$app"

ln -s /Applications "$disk/Applications"
cp "$parts/window-layout" "$disk/.DS_Store"
image=$out/Echea-$version.dmg
hdiutil create -quiet -ov -format UDZO -fs HFS+ -volname Echea -srcfolder "$disk" "$image"
hdiutil verify -quiet "$image"
rm -rf "$out/Echea.app"
cp -R "$app" "$out/"
echo "Made $image ($(du -h "$image" | cut -f1 | tr -d ' '))"
