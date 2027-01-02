#!/usr/bin/env bash
# Builds public/effects.wasm: Echea's own effects, for the demo song to go through. Run it
# again after a change to crates/fq-browser, or to an effect that the website uses, because
# the job that publishes the website does not build Rust.
set -euo pipefail
cd "$(dirname "$0")/.."
command -v cargo >/dev/null || PATH="$HOME/.cargo/bin:$PATH"
CARGO_TARGET_DIR=target/wasm cargo build -p fq-browser --release --locked --target wasm32-unknown-unknown
install -m 644 target/wasm/wasm32-unknown-unknown/release/fq_browser.wasm website/public/effects.wasm
