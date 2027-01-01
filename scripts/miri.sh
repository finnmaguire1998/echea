#!/usr/bin/env bash
# Runs the engine's tests under Miri, a slow interpreter that finds memory errors
# and mistakes between threads. Run it when crates/fq-engine changes.
# Usage: scripts/miri.sh [thread orders]
#        scripts/miri.sh --part K/N
# Give a number only to measure how long the largest set takes with it. A run
# with fewer than the default does not count as passing.
# --part shares the thread orders between N machines (2 to 8), to finish sooner.
# Run every part, from 1 to N, on the same commit: only all of them together pass.
set -euo pipefail
cd "$(dirname "$0")/.."
# Apps started before Rust was installed may not have it on their PATH.
command -v cargo >/dev/null || PATH="$HOME/.cargo/bin:$PATH"

default=32
usage() {
  echo "Usage: scripts/miri.sh [thread orders, $default if left out], or --part K/N" >&2
  exit 2
}
part=1
parts=1
orders=$default
if [ "${1:-}" = --part ]; then
  # At most 8 parts, because the smallest shared set has 8 thread orders.
  [[ $# -eq 2 && $2 =~ ^([1-8])/([2-8])$ ]] || usage
  part=${BASH_REMATCH[1]}
  parts=${BASH_REMATCH[2]}
  [ "$part" -le "$parts" ] || usage
else
  orders=${1:-$default}
  case $orders in
    *[!0-9]* | 0*) usage ;;
  esac
fi

# Pinned, because a new nightly can change what Miri accepts.
nightly=nightly-2026-12-27
installed=$(rustup component list --toolchain "$nightly" --installed 2>/dev/null || true)
if ! grep -q '^miri' <<<"$installed" || ! grep -q '^rust-src' <<<"$installed"; then
  echo "Miri is not installed, so nothing was checked. Install it once with:" >&2
  echo "  rustup toolchain install $nightly --profile minimal --component miri,rust-src" >&2
  exit 1
fi

# Runs tests in several thread orders, and stops the script if any fail. Miri
# already uses every core, so the sets run one after another.
miri() { # <what it runs> <number of thread orders> <arguments for cargo miri test...>
  local start=$SECONDS status=0 from=0 to=$2
  # A set with one order can't be shared, so the first part runs it.
  if [ "$2" -eq 1 ]; then
    [ "$part" -eq 1 ] || return 0
  else
    from=$(($2 * (part - 1) / parts))
    to=$(($2 * part / parts))
  fi
  echo "== $1, thread orders: $from to $((to - 1)) of $2"
  # Ordinary tests build these optimised. Here they are built as written.
  MIRIFLAGS="-Zmiri-many-seeds=$from..$to" cargo "+$nightly" miri test -p fq-engine --locked \
    --config profile.dev.package.fq-engine.opt-level=0 \
    --config profile.dev.package.fq-dsp.opt-level=0 "${@:3}" || status=$?
  if [ $status -ne 0 ]; then
    echo "== Failed after $((SECONDS - start)) s. Miri found a problem, or could not run."
    exit $status
  fi
  echo "== Passed in $((SECONDS - start)) s"
}

# The nodes, player, effect, conductor, cue and phrase modules start no threads, in their code or their
# tests, so one order is enough for them. They run with every other test below. The one
# exception, in the conductor, has a set of its own.
miri "Tests between threads" "$orders" --lib -- --quiet \
  --skip nodes:: --skip player:: --skip effect:: --skip conductor:: --skip cue:: \
  --skip phrase:: --skip random_graphs
miri "A place read while it changes" "$orders" --lib -- --quiet a_place_is_never_read_half_written
# The other tests of cues play whole bars, and each takes many minutes here. They still run
# in scripts/check.sh, and the cue module has no unsafe code.
miri "Sounds that start in time" 1 --lib -- --quiet \
  cue::tests::the_first_sample_after_play_is_a_bar_line \
  cue::tests::a_loop_without_the_song_follows_the_tempo_from_its_own_next_bar \
  cue::tests::a_new_cue_ends_a_loop
miri "Random graphs" 8 --lib -- --quiet random_graphs
# These four player tests each take many minutes here. They still run in
# scripts/check.sh, and the player module has no unsafe code.
miri "Every other test and documentation example" 1 -- --quiet \
  --skip cue:: \
  --skip the_loop_does_not_drift \
  --skip repeated_edits_never_skip_or_repeat_a_note \
  --skip an_edit_on_the_block_where_a_note_is_due_does_not_skip_it \
  --skip random_use_leaves_no_note_stuck_and_never_clicks

if [ "$parts" -gt 1 ]; then
  echo "Part $part of $parts passed, in $SECONDS s, on commit $(git rev-parse HEAD)."
  echo "Miri passes only when every part, 1 to $parts, has passed on that commit."
  exit 0
fi
echo "Miri found no problems, in $SECONDS s."
if [ "$orders" -lt $default ]; then
  echo "This tried $orders thread orders, not $default, so it does not count as passing."
fi
