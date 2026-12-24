#!/usr/bin/env bash
# Builds the wasm package for the browser preview and for Node tests.
# Requires: rustup target wasm32-unknown-unknown, and wasm-bindgen-cli 0.2.130
# (cargo install --locked wasm-bindgen-cli --version 0.2.130).
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build -p tpt-av-audio-web --target wasm32-unknown-unknown --release
WASM=target/wasm32-unknown-unknown/release/tpt_av_audio_web.wasm
wasm-bindgen --target web --out-dir tpt-av-audio-web/web/pkg "$WASM"
wasm-bindgen --target nodejs --out-dir tpt-av-audio-web/web/pkg-node "$WASM"
# web/package.json is "type": "module", so mark the CommonJS Node build explicitly.
printf '{\n  "type": "commonjs"\n}\n' > tpt-av-audio-web/web/pkg-node/package.json
