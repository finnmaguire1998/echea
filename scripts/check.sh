#!/usr/bin/env bash
# Runs every fast check. Independent checks run side by side.
# Usage: scripts/check.sh [mac]
# With no argument it runs everything, and only that records that the checks
# passed. .github/workflows/check.yml runs everything on Linux, and on a Mac runs
# `mac`: what builds or behaves differently there.
set -euo pipefail
if [[ $# -gt 1 || ! ${1:-} =~ ^(mac)?$ ]]; then
  echo "Usage: scripts/check.sh [mac]" >&2
  exit 2
fi
part=${1:-all}
cd "$(dirname "$0")/.."
# Apps started before Rust was installed may not have it on their PATH.
command -v cargo >/dev/null || PATH="$HOME/.cargo/bin:$PATH"

# Prints a fingerprint of every file git would commit, without staging anything.
# The steps are joined because `set -e` does not reach inside $(...). Carrying on
# after a failure would print the fingerprint of other files.
fingerprint() {
  local index status=0
  index=$(mktemp) || return 1
  cp "$(git rev-parse --git-path index)" "$index" \
    && GIT_INDEX_FILE=$index git add --all \
    && GIT_INDEX_FILE=$index git write-tree || status=1
  rm -f "$index"
  if [ $status -ne 0 ]; then
    echo "Checks stopped: git could not read every file here, so there is no way to say which files were checked." >&2
  fi
  return $status
}
if [ "$part" = all ]; then
  before=$(fingerprint)
fi

.claude/hooks/test.sh
scripts/test-board.sh
scripts/test-miri.sh
scripts/test-check.sh
scripts/test-app-changed.sh
scripts/test-make-mac-app.sh
scripts/test-version.sh
scripts/check-version.sh
scripts/test-licences.sh
scripts/licences.py --check
cargo fmt --all --check
# Downloads every system's libraries first. One test reads them all with `--offline`,
# and an empty machine has none yet.
cargo fetch --locked
cargo clippy --workspace --all-targets --locked -- -D warnings

pids=()
if [ "$part" = mac ]; then
  # Of the app's many tests, only some need a Mac. scripts/test-check.sh fails if
  # a file with such a test is left out here.
  cargo test --workspace --exclude fq-app --locked --no-fail-fast & pids+=($!)
  cargo test -p fq-app --locked --no-fail-fast -- layout_tests export::tests midi::tests actions::tests windows::tests & pids+=($!)
else
  cargo test --workspace --locked --no-fail-fast & pids+=($!)
  cargo deny --locked check licenses bans sources & pids+=($!)
  # A separate target directory avoids waiting on cargo's build lock.
  if [ -d crates/fq-engine ]; then
    CARGO_TARGET_DIR=target/wasm cargo build -p fq-engine -p fq-devices -p fq-compiler -p fq-time -p fq-model -p fq-dsp -p fq-format -p fq-media -p fq-maker -p fq-master --locked --target wasm32-unknown-unknown & pids+=($!)
  fi
fi

status=0
for pid in "${pids[@]}"; do wait "$pid" || status=1; done
if [ $status -eq 0 ] && [ "$part" = mac ]; then
  echo "The Mac checks passed. Only a run of all the checks records that they passed."
elif [ $status -eq 0 ]; then
  echo "All checks passed."
  # .claude/hooks/require-checks.sh reads this before a pull request is opened.
  after=$(fingerprint)
  if [ "$after" = "$before" ]; then
    echo "$before" > "$(git rev-parse --git-path fq-checked-tree)"
    # .claude/hooks/require-review.sh reads this list before a merge. Only a Mac
    # counts, because other systems leave out the Mac code.
    if [ "$(uname)" = Darwin ]; then
      echo "$before" >> "$(git rev-parse --git-common-dir)/fq-checked-trees"
    fi
    if [ "$before" != "$(git rev-parse 'HEAD^{tree}')" ]; then
      echo "Some files are not committed yet. Commit or remove them before opening a pull request."
    fi
  else
    echo "Files changed during the run, so run the checks again before opening a pull request."
  fi
else
  echo "Some checks failed."
fi
exit $status
