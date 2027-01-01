#!/usr/bin/env bash
# Tests scripts/check-website.sh on small made-up sites, and on the real one.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
check="$here/check-website.sh"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
failures=0
count=0

# A small site that passes, made again for each case.
site() {
  rm -rf "$tmp/site"
  mkdir -p "$tmp/site/img" "$tmp/site/audio"
  touch "$tmp/site/img/a.webp" "$tmp/site/audio/drums.mp3" "$tmp/site/audio/fx-echo.mp3"
  cat >"$tmp/site/index.html" <<'PAGE'
<link rel="icon" href="data:,">
<a href="#top">Top</a> <a href="https://example.com/">A link someone may follow</a>
<img src="img/a.webp" alt="">
<script>
const TRACKS=['Drums'];
const FX=[['echo','Echo']];
</script>
PAGE
}

# Usage: run <name> <expected status> [text expected in the report]
run() {
  local status=0
  count=$((count + 1))
  "$check" "$tmp/site" >"$tmp/out" 2>&1 || status=$?
  if [ "$status" -ne "$2" ] || { [ -n "${3-}" ] && ! grep -qF -- "$3" "$tmp/out"; }; then
    failures=$((failures + 1))
    echo "FAILED: $1: expected $2 and '${3-}', got $status:" >&2
    cat "$tmp/out" >&2
  fi
}

add() { echo "$1" >>"$tmp/site/index.html"; }

site; run "a good site" 0
site; rm "$tmp/site/img/a.webp"; run "a missing picture" 1 "img/a.webp"
site; rm "$tmp/site/audio/drums.mp3"; run "a missing track" 1 "audio/drums.mp3"
site; rm "$tmp/site/audio/fx-echo.mp3"; run "a missing effect" 1 "audio/fx-echo.mp3"
site; add '<a href="help.html">Help</a>'; run "a link to a missing page" 1 "help.html"
site; add '<img src="/img/a.webp">'; run "a path from the root" 1 "not relative"
site; add '<script src="https://example.com/a.js"></script>'; run "a script from elsewhere" 1 "another site"
site; add '<link rel="stylesheet" href="https://example.com/a.css">'; run "styles from elsewhere" 1 "another site"
site; add '<img srcset="//example.com/a.webp 2x">'; run "a picture from elsewhere" 1 "another site"
site; add '<style>body{background:url("https://example.com/a.png")}</style>'; run "a style that loads from elsewhere" 1 "another site"
site; add '<style>@import "https://example.com/a.css";</style>'; run "an imported style sheet" 1 "another site"
site; add '<script>fetch("https://example.com/")</script>'; run "a request from the script" 1 "another site"
site; sed -i.bak '/const TRACKS/d' "$tmp/site/index.html"; run "no list of tracks" 1 "TRACKS"
site; rm "$tmp/site/index.html"; run "no page" 1 "index.html"

count=$((count + 1))
if ! "$check" >"$tmp/out" 2>&1; then
  failures=$((failures + 1))
  echo "FAILED: the real site:" >&2
  cat "$tmp/out" >&2
fi

echo "$((count - failures)) of $count passed"
[ "$failures" -eq 0 ]
