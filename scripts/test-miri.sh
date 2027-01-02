#!/usr/bin/env bash
# Tests miri.sh with a pretend `cargo` and `rustup`, so it runs no tests.
set -uo pipefail
script=$(cd "$(dirname "$0")" && pwd)/miri.sh

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/bin"
export PATH="$tmp/bin:$PATH" FAKE_LOG=$tmp/log
printf '#!/bin/sh\nprintf "miri\\nrust-src\\n"\n' >"$tmp/bin/rustup"
# Asked to list the tests, it names the ones in $FAKE_TESTS. Otherwise it records
# the set it is asked to run: its thread orders and its arguments.
cat >"$tmp/bin/cargo" <<'FAKE'
#!/bin/sh
case " $* " in
  *" --list "*) for name in $FAKE_TESTS; do echo "$name: test"; done ;;
  *) echo "${MIRIFLAGS#-Zmiri-many-seeds=} $*" >>"$FAKE_LOG" ;;
esac
FAKE
export FAKE_TESTS="a::one a::two b::three b::four b::five c::six c::seven c::eight c::nine d::ten"
chmod +x "$tmp/bin"/*

failures=0
fail() { failures=$((failures + 1)); echo "FAILED: $1" >&2; }
# Runs the script and leaves the thread orders of each set in $ran, on one line.
run() {
  : >"$FAKE_LOG"
  "$script" "$@" >"$tmp/out" 2>&1
  status=$?
  ran=$(cut -d' ' -f1 "$FAKE_LOG" | tr '\n' ' ')
}
expect() { # <name> <status> <thread orders> <text in the output>
  if [ $status -ne "$2" ] || [ "$ran" != "$3" ] || ! grep -qF -- "$4" "$tmp/out"; then
    fail "$1: got status $status, sets '$ran': $(cat "$tmp/out")"
  fi
}

run
expect "the whole run" 0 "0..32 0..32 0..1 0..8 0..1 " "Miri found no problems"
if grep -q "does not count" "$tmp/out"; then fail "the whole run counts"; fi
run 4
expect "fewer thread orders" 0 "0..4 0..4 0..1 0..8 0..1 " "does not count"

# Between them, the parts run every thread order once.
run --part 1/4
expect "the first part" 0 "0..8 0..8 0..1 0..2 0..1 0..1 0..1 " "Part 1 of 4 passed"
run --part 2/4
expect "a later part" 0 "8..16 8..16 2..4 0..1 " "Part 2 of 4 passed"
run --part 4/4
expect "the last part" 0 "24..32 24..32 6..8 0..1 " "every part"
run --part 3/3
expect "uneven parts" 0 "21..32 21..32 5..8 0..1 " "Part 3 of 3 passed"

# The largest set is too slow for one machine, so its tests are shared by name.
# Each must run in exactly one part, and what cannot be listed in the first.
for parts in 2 8; do
  : >"$tmp/named"
  : >"$tmp/rest"
  for part in $(seq $parts); do
    run --part "$part/$parts"
    share=$(grep -- ' --exact ' "$FAKE_LOG" | sed 's/.* --exact //')
    [ -n "$share" ] || fail "part $part of $parts runs none of the other tests"
    tr ' ' '\n' <<<"$share" >>"$tmp/named"
    grep -E -- " --doc | --test " "$FAKE_LOG" >>"$tmp/rest"
  done
  [ "$(sort "$tmp/named")" = "$(tr ' ' '\n' <<<"$FAKE_TESTS" | sort)" ] ||
    fail "with $parts parts, each test must run once: $(tr '\n' ' ' <"$tmp/named")"
  [ "$(grep -c -- ' --doc ' "$tmp/rest")" = 1 ] && [ "$(grep -c -- " --test " "$tmp/rest")" = 1 ] ||
    fail "with $parts parts, the documentation examples and separate tests must run once"
done

# A part that cannot learn the names must not pass.
FAKE_TESTS='' run --part 2/8
[ $status -ne 0 ] || fail "an empty list of tests passes"

for wrong in "--part" "--part 0/4" "--part 5/4" "--part 1/9" "--part 1" "--part a/b" "0" "x"; do
  # shellcheck disable=SC2086 # each word is one argument
  run $wrong
  expect "refuses '$wrong'" 2 "" "Usage"
done

# The engine is tested as written, although ordinary tests build it optimised.
run
if [ "$(grep -c 'profile.dev.package.fq-engine.opt-level=0' "$FAKE_LOG")" != 5 ]; then
  fail "Miri must build the engine unoptimised"
fi

if [ $failures -gt 0 ]; then echo "$failures miri.sh tests failed." >&2; exit 1; fi
echo "All miri.sh tests passed."
