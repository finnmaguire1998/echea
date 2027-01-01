#!/usr/bin/env bash
# Tests scripts/check-website.sh on small made-up sites, and on the real one once
# it has been built.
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
<a href="/echea/">Home</a> <a href="/echea/#features">Features</a>
<img src="img/a.webp" alt="">
<button data-track="drums">Drums</button>
PAGE
  mkdir "$tmp/site/features"
  echo '<button data-clip="fx-echo">Echo</button>' >"$tmp/site/features/index.html"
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
site; add '<img src="/img/a.webp">'; run "a path from the root" 1 "not under /echea/"
site; add '<script src="https://example.com/a.js"></script>'; run "a script from elsewhere" 1 "another site"
site; add '<link rel="stylesheet" href="https://example.com/a.css">'; run "styles from elsewhere" 1 "another site"
site; add '<img srcset="//example.com/a.webp 2x">'; run "a picture from elsewhere" 1 "another site"
site; add '<style>body{background:url("https://example.com/a.png")}</style>'; run "a style that loads from elsewhere" 1 "another site"
site; add '<style>@import "https://example.com/a.css";</style>'; run "an imported style sheet" 1 "another site"
site; add '<script>fetch("https://example.com/")</script>'; run "a request from the script" 1 "another site"
site; sed -i.bak '/data-track/d' "$tmp/site/index.html"; run "no tracks" 1 "index.html has no tracks"
site; rm "$tmp/site/features/index.html"; run "no effects" 1 "features/index.html has no effects"
site; add '<img src=https://example.com/a.png>'; run "an unquoted address elsewhere" 1 "another site"
site; add '<img src=img/missing.png>'; run "an unquoted missing picture" 1 "img/missing.png"
site; add '<img alt="a>b" src="https://example.com/a.png">'; run "a bracket in an attribute" 1 "another site"
site; add '<style>body{background:url(img/missing.png)}</style>'; run "a missing background" 1 "img/missing.png"
site; add '<script>new Audio("https://example.com/a.mp3")</script>'; run "a sound made by the script" 1 "another site"
site; add '<script>navigator.sendBeacon("https://example.com/")</script>'; run "a beacon" 1 "another site"
site; add '<script>import "https://example.com/a.js"</script>'; run "an import" 1 "another site"
site; add '<meta http-equiv="refresh" content="0;url=https://example.com/">'; run "a redirect" 1 "another site"
site; add '<img src="https://example.com/${a}.png">'; run "a made-up address elsewhere" 1 "another site"
site; add '<img src="../outside.png">'; touch "$tmp/outside.png"; run "a file outside the site" 1 "outside"
site; add '<img src="/echea/img/missing.png">'; run "a missing file under the site's address" 1 "img/missing.png"
site; add '<img srcset="img/a.webp 1x, //example.com/a.webp 2x">'; run "a second picture from elsewhere" 1 "another site"
site; mkdir "$tmp/site/help"; echo '<img src="../img/a.webp">' >"$tmp/site/help/index.html"; add '<a href="help/">Help</a>'; run "a page in a folder" 0
site; mkdir "$tmp/site/help"; echo '<img src="img/a.webp">' >"$tmp/site/help/index.html"; run "a wrong path in a page in a folder" 1 "help/index.html"
site; echo 'fetch("https://example.com/")' >"$tmp/site/a.js"; run "a script file that loads from elsewhere" 1 "another site"
site; echo 'body{background:url(img/missing.png)}' >"$tmp/site/a.css"; run "a style sheet naming a missing file" 1 "img/missing.png"
site; add '<code>git clone https://example.com/a</code>'; run "an address shown as a command to type" 0
site; add '<code><img src="https://example.com/a.png"></code>'; run "a picture from elsewhere inside code" 1 "another site"
count=$((count + 1))
site
if ! "$check" "$tmp/site/" >"$tmp/out" 2>&1; then
  failures=$((failures + 1))
  echo "FAILED: a folder given with a slash at the end:" >&2
  cat "$tmp/out" >&2
fi
site; rm "$tmp/site/index.html"; run "no page" 1 "index.html"

count=$((count + 1))
if [ -f "$here/../website/dist/index.html" ] && ! "$check" >"$tmp/out" 2>&1; then
  failures=$((failures + 1))
  echo "FAILED: the real site:" >&2
  cat "$tmp/out" >&2
fi

echo "$((count - failures)) of $count passed"
[ "$failures" -eq 0 ]
