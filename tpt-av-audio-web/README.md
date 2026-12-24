# tpt-av-audio-web

A browser preview of the tpt-audio engine. The engine is compiled to WebAssembly.
Audio runs in an AudioWorklet, and a main-thread mirror draws the timeline and
exports files.

This crate is not published (`publish = false`). It does not depend on the
facade or on `tpt-av-audio-io`, so it stays buildable for `wasm32-unknown-unknown`.

## Build and run

```sh
bash tpt-av-audio-web/build.sh          # needs wasm-bindgen-cli 0.2.130
cd tpt-av-audio-web/web
npm ci
npm run serve                            # http://127.0.0.1:8080/index.html
```

Click **Start audio** first. Browsers keep audio suspended until a user gesture.

## Tests

```sh
cargo test -p tpt-av-audio-web           # native unit tests
cd tpt-av-audio-web/web
npm run test:node                        # control instance, Node build
npx playwright install chromium
npm run test:e2e                         # one headless-Chromium smoke test
```

## Scope

- Browsers: current Chrome, Firefox and Safari (best effort). Only Chromium is tested.
- Decoding: WAV only, from memory.
- Not included: hosting, microphone recording, plugins (CLAP is native-only).
