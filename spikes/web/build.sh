#!/usr/bin/env bash
# Builds the browser synth into target/web. With --serve, also shows it to
# browsers on this computer until you press Ctrl-C.
set -euo pipefail
cd "$(dirname "$0")/../.."
command -v cargo >/dev/null || PATH="$HOME/.cargo/bin:$PATH"

site=target/web
mkdir -p "$site"
CARGO_TARGET_DIR=target/wasm cargo build -p web-synth --lib --release --locked --target wasm32-unknown-unknown
cp target/wasm/wasm32-unknown-unknown/release/web_synth.wasm "$site/synth.wasm"
cargo run -p web-synth --bin web-reference --release --locked -- "$site/reference.f32"
cp spikes/web/page/* "$site"

if [ "${1:-}" = --serve ]; then
  exec python3 spikes/web/serve.py "$site"
fi
