# Changelog — tpt-av-audio-web

All notable changes to this crate are documented here. See the
[workspace CHANGELOG](../CHANGELOG.md) for the full cross-crate history
and the versioning scheme. This crate is not published (`publish = false`).

## [0.1.0] — Unreleased

### Added
- The engine compiled to WebAssembly, with a browser preview. Audio runs in an AudioWorklet.
  A mirror instance on the main thread draws the timeline and exports files. Every command is
  checked against the worklet's ids, so the two cannot drift silently.
- Playback, timeline editing (add track, add clip, move, remove), and undo and redo.
- Export to WAV (16-bit, 24-bit, float) or FLAC (16-bit, 24-bit).
- WAV decoding from memory. Other formats are not decoded in the browser.
- `build.sh`, which builds the WebAssembly package with wasm-bindgen-cli 0.2.130.
- Tests: native unit tests, Node tests for the control instance (`npm run test:node`), and one
  headless-Chromium smoke test (`npm run test:e2e`). A CI job runs them.

### Changed
- Relies on `WavWriter::finalize` returning the inner writer, so an in-memory export buffer can
  be recovered (see `tpt-av-audio-utils`).

### Known limitations
- Browsers: current Chrome, Firefox, and Safari, on a best-effort basis. Only Chromium is tested.
- No SharedArrayBuffer. The app is served on localhost only and is not hosted or published.
- No hosting, microphone recording, or plugins. CLAP is native-only.
