#!/usr/bin/env bash
# Tests licences.py on a made-up app and libraries. Needs no internet.
set -euo pipefail
script=$(cd "$(dirname "$0")" && pwd)/licences.py
command -v cargo >/dev/null || PATH="$HOME/.cargo/bin:$PATH"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail() { echo "FAILED: $1" >&2; exit 1; }

# <folder> <package name> <licence> <rest of Cargo.toml>
package() {
  mkdir -p "$work/$1/src"
  printf '[package]\nname = "%s"\nversion = "1.0.0"\nedition = "2021"\nlicense = "%s"\nauthors = ["The %s people"]\n%b' \
    "$2" "$3" "$2" "$4" >"$work/$1/Cargo.toml"
  touch "$work/$1/src/lib.rs"
}
package app fq-app GPL-3.0-or-later '[dependencies]\nwith-file = { path = "../with-file" }\n\n[dev-dependencies]\nonly-tests = { path = "../only-tests" }\n\n[workspace]\n'
package with-file with-file MIT '[features]\nextra = ["dep:switched-off"]\n\n[dependencies]\nswitched-off = { path = "../switched-off", optional = true }\nno-file = { path = "../no-file" }\nmakes-code = { path = "../makes-code" }\n'
package no-file no-file 'MIT OR Apache-2.0' ''
package makes-code makes-code MIT '[lib]\nproc-macro = true\n'
# A test's own settings must not add a library to the list.
package only-tests only-tests MIT '[dependencies]\nwith-file = { path = "../with-file", features = ["extra"] }\n'
package switched-off switched-off MIT ''
echo "Copyright (c) The with-file author" >"$work/with-file/LICENSE-MIT"

(cd "$work/app" && cargo generate-lockfile --offline --quiet)

run() { python3 "$script" --manifest-path "$work/app/Cargo.toml" --output "$work/list.md" --no-extra "$@"; }

run >/dev/null || fail "the list was not made"
list=$(cat "$work/list.md")
for wanted in '| with-file | 1.0.0 | MIT |' '| no-file | 1.0.0 | MIT OR Apache-2.0 |' \
  'Copyright (c) The with-file author' 'Apache License'; do
  grep -qF -- "$wanted" <<<"$list" || fail "the list lacks: $wanted"
done
for unwanted in only-tests makes-code switched-off fq-app; do
  if grep -qF -- "$unwanted" <<<"$list"; then fail "$unwanted does not ship, but is listed"; fi
done
run --check >/dev/null || fail "a list just made does not pass"

grep -vF '| no-file |' <<<"$list" >"$work/list.md"
if said=$(run --check 2>&1); then fail "a missing library passed"; fi
grep -qF no-file <<<"$said" || fail "the check does not name the missing library"

run >/dev/null
sed -i.bak 's/The with-file author/Someone else/' "$work/list.md"
if run --check >/dev/null 2>&1; then fail "a changed licence text passed"; fi

# A library with no licence file and no standard text to use instead stops the script.
package no-file no-file LicenseRef-own ''
if said=$(run 2>&1); then fail "an unknown licence passed"; fi
grep -qF no-file <<<"$said" || fail "the script does not name the library it cannot list"
echo "The licence list's tests passed."
