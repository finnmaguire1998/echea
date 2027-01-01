#!/usr/bin/env bash
# Tests make-mac-app.sh with a tiny program in place of the app. Opens no windows.
set -euo pipefail
script=$(cd "$(dirname "$0")" && pwd)/make-mac-app.sh
if [ "$(uname)" != Darwin ]; then
  echo "Skipped the Mac app's tests: they need a Mac."
  exit 0
fi

work=$(mktemp -d)
mounted=''
clean_up() {
  if [ -n "$mounted" ]; then hdiutil detach -quiet "$mounted" || true; fi
  rm -rf "$work"
}
trap clean_up EXIT
fail() { echo "FAILED: $1" >&2; exit 1; }

printf '#include <stdio.h>\nint main(void) { puts("ran"); }\n' >"$work/tiny.c"
cc -arch arm64 -mmacosx-version-min=12.3 -o "$work/tiny" "$work/tiny.c"
# Run from elsewhere, with a space in the name of the folder.
(cd "$work" && "$script" --program tiny --out "out put" >/dev/null)
images=("$work/out put"/Echea-*.dmg)
[ ${#images[@]} -eq 1 ] && [ -f "${images[0]}" ] || fail "there should be one disk image"

mkdir "$work/disk"
hdiutil attach -quiet -nobrowse -readonly -mountpoint "$work/disk" "${images[0]}"
mounted=$work/disk
[ "$(readlink "$mounted/Applications")" = /Applications ] || fail "no link to the Applications folder"
[ -s "$mounted/.DS_Store" ] || fail "no window layout"

# What dragging it to the Applications folder does.
cp -R "$mounted/Echea.app" "$work/Echea.app"
app=$work/Echea.app
codesign --verify --strict --deep "$app" || fail "the signature does not cover the app"
codesign -d -v "$app" 2>&1 | grep '^Sealed Resources version=' >/dev/null \
  || fail "only the program is signed, not the app around it"
[ "$("$app/Contents/MacOS/echea")" = ran ] || fail "the program does not run"

value() { plutil -extract "$1" raw -o - "$app/Contents/Info.plist"; }
version=$(value CFBundleShortVersionString)
[ "${images[0]##*/}" = "Echea-$version.dmg" ] || fail "the file's name and the app disagree on the version"
[ "$(value CFBundleVersion)" = "$version" ] || fail "the two versions differ"
[ "$(value LSMinimumSystemVersion)" = 12.3 ] || fail "wrong oldest macOS"
[ -x "$app/Contents/MacOS/$(value CFBundleExecutable)" ] || fail "no program by that name"
[ -s "$app/Contents/Resources/$(value CFBundleIconFile).icns" ] || fail "no icon"
iconutil --convert iconset --output "$work/Echea.iconset" "$app/Contents/Resources/Echea.icns" \
  || fail "macOS cannot read the icon"
if xcrun --find actool >/dev/null 2>&1; then
  [ "$(value CFBundleIconName)" = Echea ] || fail "the light and dark icons are not named"
  xcrun assetutil --info "$app/Contents/Resources/Assets.car" >"$work/icons.json"
  grep -i '"Appearance".*Dark' "$work/icons.json" >/dev/null || fail "no dark icon"
else
  echo "Skipped the light and dark icons: they need Xcode."
fi
[ -s "$app/Contents/Resources/LICENSE" ] || fail "no licence"
cmp -s "${script%/*}/../THIRD-PARTY-LICENCES.md" "$app/Contents/Resources/THIRD-PARTY-LICENCES.md" \
  || fail "no list of the libraries' licences"

# Changing anything in the app has to break its signature.
echo changed >>"$app/Contents/Resources/LICENSE"
if codesign --verify --strict "$app" 2>/dev/null; then fail "a changed app still passes"; fi

cc -arch x86_64 -o "$work/intel" "$work/tiny.c"
if "$script" --program "$work/intel" --out "$work/intel-out" >/dev/null 2>&1; then
  fail "a program for Intel was packed"
fi

# A program that would show who built it.
printf '#include <stdio.h>\nint main(void) { puts("%s/secret"); }\n' "$HOME" >"$work/home.c"
cc -arch arm64 -o "$work/home" "$work/home.c"
if said=$("$script" --program "$work/home" --out "$work/home-out" 2>&1); then
  fail "a program containing the home folder was packed"
fi
case $said in *"path of your home folder"*) ;; *) fail "refused for another reason: $said" ;; esac
echo "The Mac app's tests passed."
