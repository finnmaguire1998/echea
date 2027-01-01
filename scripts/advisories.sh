#!/usr/bin/env bash
# Looks for known security faults in the libraries we use.
# It is not part of scripts/check.sh because it downloads the latest list.
set -euo pipefail
cd "$(dirname "$0")/.."
# Apps started before Rust was installed may not have it on their PATH.
command -v cargo >/dev/null || PATH="$HOME/.cargo/bin:$PATH"

if ! cargo deny --version >/dev/null; then
  echo "Nothing was checked: cargo-deny is missing. Install it with 'cargo install cargo-deny --locked'." >&2
  exit 1
fi
# An old list could miss a new fault, so never fall back to one.
if ! cargo deny --locked fetch db; then
  echo "Nothing was checked: the list of known faults could not be downloaded." >&2
  exit 1
fi
cargo deny --locked check advisories
