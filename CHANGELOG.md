# Changelog

All notable changes to tpt-audio are documented here.

## Versioning scheme

tpt-audio follows [Semantic Versioning](https://semver.org/) (`MAJOR.MINOR.PATCH`):

- **MAJOR** — breaking changes to a crate's public API or the timeline JSON format.
- **MINOR** — new features in a backwards-compatible way (new backends, new DSP).
- **PATCH** — backwards-compatible bug fixes and hardening.

Pre-release builds use the `-alpha.N` / `-beta.N` / `-rc.N` suffixes (e.g. `0.1.0-rc.1`).
All crates in the workspace share a single version number defined in the root
`Cargo.toml` (`workspace.package.version`).

## [0.1.0] — 2026-12-25 (engine pivot)

This release pivots the repository from the **router/mixer desktop app** into
the **`tpt-av-audio-*` non-destructive audio engine library workspace**
described in `spec2.txt`. The complete old app (crates, installer manifests,
packaging, signing/website docs, `spec.txt`) has been split out into its own
repository, [`tpt-mixer`](https://github.com/tpt-solutions/tpt-mixer)
(formerly archived here under `legacy/`).

Published to crates.io at 0.1.0 on 2026-12-25: `tpt-av-audio-utils`,
`tpt-av-audio-timeline`, `tpt-av-audio-io`, `tpt-av-audio-plugin`,
`tpt-av-audio-core`, and the `tpt-av-audio` facade. `tpt-av-audio-ffi` ships as GitHub
release artifacts (`publish = false`). `tpt-av-audio-web` and `tpt-av-audio-py` are not
published.

### Added — C ABI surface (2026-12-25)
- **`tpt-av-audio-ffi`** now exposes the rest of the engine's surface:
  - **Waveform overviews** (`tpt_av_overview_*`, `tpt_av_engine_overview`): min/max
    peak buckets from a file or an engine asset, with per-bucket and frame-window reads.
  - **Background decoding** (`tpt_av_engine_spawn_decode_workers`,
    `tpt_av_engine_queue_asset`, `tpt_av_engine_poll_completed`): completions queue
    until polled, so none are lost.
  - **CLAP plugins** (`tpt_av_plugin_*`): discovery, loading, parameters (including
    sample-accurate changes), note events, and in-place block processing.
- The header only gained declarations. Existing signatures are unchanged.

### Added — browser preview (2026-12-24)
- **`tpt-av-audio-web`**: the engine compiled to WebAssembly, with a small browser
  preview. The audio runs in an AudioWorklet and commands are sent to it as messages.
  A mirror instance on the main thread draws the timeline and exports files. Every
  command is checked against the worklet's ids, so the two cannot drift silently.
  - Playback, timeline editing (add track, add clip, move, remove), undo and redo,
    and export to WAV (16-bit, 24-bit, float) or FLAC (16-bit, 24-bit).
  - WAV decoding in the browser, from memory. Other formats are not decoded there.
  - Node tests for the control instance and one headless-Chromium smoke test.
  - Browsers: current Chrome, Firefox and Safari (best effort). No SharedArrayBuffer.
    Served on localhost only; the app is not hosted or published.
  - Built by `tpt-av-audio-web/build.sh`, which needs wasm-bindgen-cli 0.2.130.

### Changed — browser preview (2026-12-24)
- **`tpt-av-audio-utils`**: `WavWriter::finalize` now returns the inner writer
  (`Result<W, AudioError>`, was `Result<(), AudioError>`), so an in-memory buffer can
  be recovered. Callers that ignored the value need `.map(|_| ())`.

### Added — CLI, examples, and export formats
- **`tpt-av` command-line tool** (`tpt-av-audio`): `inspect`, `convert`, `validate`
  (session JSON checks: unknown assets, missing audio files, clips reading past the
  end of their source), and `render` (session JSON to WAV).
- **Cookbook examples** in `tpt-av-audio/examples/`: `cookbook_undo_redo`,
  `cookbook_offline_export`, `cookbook_session_file`, `cookbook_loop_region`,
  `cookbook_metering`, `cookbook_custom_node`, `cookbook_ducking`,
  `cookbook_waveform_overview`, and `cookbook_clap_host` (needs `--features clap`).
- **WAV `WAVE_FORMAT_EXTENSIBLE` headers** (tag `0xFFFE`, common in DAW output) now read. The
  reader previously rejected them as an unsupported format.
- **Golden-audio regression test**: a fixed reference render is hashed and compared on every
  test run, so DSP changes show up as failures.
- **Session format version**: `Session` writes `format_version` (currently `1`). Files without
  the field load as version 1; files from newer versions are rejected with a clear error.
- **RF64 output** (`Container::Rf64`) for WAV files larger than 4 GiB. The offline exporter and
  `tpt-av convert` select it automatically when the data would not fit in classic RIFF.
- **WASM check**: `utils`, `timeline`, and `core` compile for `wasm32-unknown-unknown`, guarded by a
  CI job.
- **Real-time priority**: stream driver threads join MMCSS under the "Pro Audio" task on Windows, and
  move to the user-interactive QoS class on macOS (not yet run on macOS hardware).
  `StreamHandle::has_realtime_priority()` reports whether the OS granted it. Linux (rtkit) is not
  implemented yet.
- **FLAC export** (`tpt-av-audio-utils::flac::FlacWriter`): a dependency-free encoder for 16- and
  24-bit PCM, 1 to 8 channels. Every frame is valid FLAC: constant, verbatim, or fixed-predictor
  subframes with Rice coding. STREAMINFO's MD5 is left zero (a documented limit). Exposed as
  `ExportFormat::Flac16` and `Flac24` through `render_session_to_file` / `render_with_store_to`,
  the `AudioFileSink` streaming type, and `tpt-av convert|render --format flac16|flac24`. Verified
  with ffmpeg (byte-identical decode at 8, 12.345, 44.1, 48, and 96 kHz). The cadence decoder
  round-trips the same samples in a test.
- **Issue templates** for bug reports and feature requests.
- **`docs/WHICH_CRATE.md`**: how tpt-audio compares with rodio, cpal, symphonia, and kira.

- **C ABI** (`tpt-av-audio-ffi`): a `cdylib`/`staticlib` with a cbindgen header,
  `include/tpt_av_audio.h`. It covers sessions (create, load, save, edit, validate, render), offline
  convert and inspect, and a pull-model real-time engine: the caller owns the audio thread and calls
  `tpt_av_engine_render` per block. Errors come back as `TpAvStatus` codes with a thread-local message.
  Every entry point catches panics. A C smoke test is compiled and run in CI on Linux, macOS, and
  Windows, and CI fails if the header is stale.

- **Python bindings** (`tpt-av-audio-py`, module `tpt_av_audio`): `Session`, a pull-mode `Engine`
  whose `render()` returns a numpy `float32` block (or fills `out=`), `convert`, `inspect`, and a
  `Format` enum. Built with PyO3 and maturin as one abi3-py39 wheel. The GIL is released during
  rendering and decoding. Errors map to `ValueError`, `KeyError`, `OSError`, and `TpAvError`. Not
  published to PyPI. The crate sits outside the main Cargo workspace.
- **`session_problem_counts`** in the facade: the validation logic now lives in one place, shared by the
  C ABI and the Python bindings.

### Added — release tracking and tests (2026-12-25)
- **`PUBLISH.md`**: the crates.io release tracker for `tpt-av-audio-*` 0.1.0, with the
  publish order, pre-flight checks, and dry-run log. The six publishable crates were
  published in dependency order on 2026-12-25.
- **End-to-end PipeWire test** (`tpt-av-audio-io/tests/os_backend.rs`): plays a 440 Hz
  tone to a null sink through the backend and records the sink monitor with `pw-cat`.
  It runs in the Ubuntu `os-audio` CI job, but has not yet run on a PipeWire daemon.

### Fixed — review pass 2
- **WAV export past 4 GiB** wrote a corrupt header (the byte counter overflowed a `u32`).
  Writes past the RIFF limit now return an error. RF64 output (see above) removes that
  limit.
- **PipeWire capture** padded with silence on EOF, hiding a dead `pw-cat` or an unplugged
  device. EOF is now an error, surfaced through `StreamHandle::take_errors`.
- **`Engine::new` and `insert_pcm`** accepted invalid input (zero channels, zero buffer size,
  partial frames). They now return `InvalidConfig` errors.

### Changed — review pass 2
- **`WavReader::duration()` returns `u64`** (was `u32`), so long files do not overflow.
- **`tpt-av-audio-core` has no default features.** The `cadence` feature is opt-in. Cargo still
  fetches the tpt-cadence git dependency to resolve the lockfile.

### Added — engine workspace
- **`tpt-av-audio-utils`** — dependency-free foundation: `Sample` conversions
  (`f32`/`i16`/`u8`/`i32`), canonical interleaved `AudioBuffer`, frame/second/
  millisecond time math, shared `AudioError`.
- **`tpt-av-audio-timeline`** — the pure non-destructive data model:
  `Session`/`Track`/`Clip`/`AudioAsset`, `Envelope` with linear/cubic/step
  interpolation, undoable edit operations (insert/remove/move/split with
  fade continuation and envelope continuity across splits), bounded
  undo/redo `History`, and full serde support for JSON sessions.
- **`tpt-av-audio-core`** — the real-time engine:
  - `AudioGraph` + `AudioNode` (topologically ordered, real-time safe).
  - `TrackMixer` with balance-law pan, mute, and solo.
  - Built-in DSP: gain, constant-power pan, position-tracking fade, and
    resampling (`rubato` sinc offline + allocation-free linear inline).
  - `TimelineRenderer`: lock-free snapshot → PCM → clip envelopes/fades →
    track strip state → mix, with inline sample-rate conversion and playhead.
  - `TimelineState` (`arc-swap`): wait-free Main→Audio thread snapshot sync.
  - Asset management: `AssetStore` (pre-allocated PCM caches; writer-side
    mutex fixes a lost-update race between concurrent inserts), background
    `DecodePool`, lock-free `SpscRing` handoff.
  - **`tpt-cadence` integration** (behind the `cadence` feature): decodes
    WAV, AIFF, and FLAC through the cadence codec suite's real-time-safe
    `Decoder` contract, dispatched via the `DecodeRegistry`. The cadence
    codec crates are git dependencies on the `tpt-cadence` repository,
    pinned to `version = "0.1.0"`; without the feature, WAV decodes via the
    built-in fallback so CI and fresh clones build.
  - Real-time safety audit: `tests/rt_safety.rs` counts heap allocations
    through a global allocator and asserts the render path is
    allocation-free.
  - Examples: `headless_render` (timeline JSON → WAV), `simple_player`
    (WAV → live playback), `mixer_demo` (synthesized multi-track mix).
- **`tpt-av-audio-io`** — OS audio I/O with the spec §4.3 surface
  (`AudioDevice`, streams, `enumerate_devices()`):
  - WASAPI backend (Windows) ported from the old `platform-windows` crate:
    shared-mode render/capture, `AUTOCONVERTPCM` format adaptation, loopback
    capture of output devices, lazy per-thread COM init.
    *Verified live on Windows hardware.*
  - PipeWire backend (Linux) ported from `platform-linux`: device
    enumeration via `pw-dump` (streams pending the native `pipewire-rs`
    port).
  - CoreAudio backend (macOS): stub (new surface for this repo).
  - Archon: research-gated capability-broker stub (upstream API still
    unavailable).
  - `NullBackend`: dependency-free test/CI sink (`TPT_AUDIO_BACKEND=null`).
  - `VirtualRouter`: in-process mixing router (future virtual-device core).
- **`tpt-av-audio-plugin`** — hosting foundation: `HostedPlugin` trait,
  `ParameterSet`/`ParameterInfo`, envelope-driven `ParameterAutomation`
  (clip-local or session time base), `BusLayout`/`BusRouter`, and a
  smoothed `SidechainDucker`.

### Added — adoption & ergonomics
- **`tpt-av-audio` umbrella crate** — one dependency over the whole
  workspace: the `Engine` facade (timeline state + asset store + decoder
  registry + renderer pre-wired, with blocking and background asset
  loading), `play_file`/`play_file_blocking` one-call playback, and
  `offline::render_session_to_wav`.
- Ergonomics across the workspace: `Clip::new` + builder methods
  (`with_fades`, `with_volume_envelope`, …), `Session::save`/`load` JSON
  documents, `AudioBuffer::peak`/`rms`/`combined_peak` level meters.
- **PipeWire streams**: playback and capture through `pw-cat` raw f32
  pipes (`PwCatWriter`/`PwCatReader`), complementing `pw-dump`
  enumeration; the native `pipewire-rs` port remains the future upgrade.
- Security policy & supply-chain hardening: `SECURITY.md`, RustSec
  advisories and source restrictions in `cargo-deny` (new `security` CI
  job), `#![forbid(unsafe_code)]` on utils/timeline/plugin, explicit
  unsafe-block contracts in the WASAPI backend, MSRV (1.75) CI job,
  Dependabot for Actions, and `CONTRIBUTING.md`. Unsafe policy: `#![forbid(unsafe_code)]`
  on utils and timeline, `#![deny(unsafe_code)]` on plugin (its CLAP library-loading
  FFI call site is the single documented exception).

### Added — crossfades, undo, musical time
- **Crossfades**: `FadeCurve` (linear/equal-power) per clip fade with the
  renderer applying the shape, an undoable `CrossfadeEdit` that pulls the
  right clip over the left tail by the crossfade length and sets matching
  equal-power fades, and `Engine::apply_edit`/`undo`/`redo`/`can_undo`/
  `can_redo` (History-backed, session auto-republished).
- **Musical time** (`tpt-av-audio-timeline::musical`): beat/bar frame
  math from session metadata (quarter-note tempo convention,
  denominator-aware beat units), `bar_and_beat`/`frame_at_bar_beat`
  conversions and `snap_to_grid` (bar/beat/half/quarter divisions).
- **Fixed**: overlapping clips on the same track overwrote each other in
  the renderer instead of summing — clips now render into a clip-sized
  scratch and are added into the track buffer, so fades and crossfades
  blend the overlap (found by the new crossfade test, never covered before).

### Added — tooling & policy
- `deny.toml` (cargo-deny): permissive-only dependency policy; GPL-2.0,
  GPL-3.0, LGPL-2.1/3.0, AGPL-3.0, and MPL-2.0 are denied (plus
  `Unicode-3.0` allowed for `unicode-ident`, a transitive serde dependency).
- CLAP plugin hosting (`tpt-av-audio-plugin`, `clap` feature): `ClapPluginNode`
  loads `.clap` bundles via `clack-host` and is adapted onto the engine graph
  through the `tpt-av-audio` facade's `clap` feature.
- CI: new `licenses` job running cargo-deny; CI now also triggers on the
  `master` branch.
- Workspace: `[workspace.package]` (version 0.1.0, edition 2021, license
  `MIT OR Apache-2.0`, rust-version 1.75) and shared `[workspace.dependencies]`.
  The `clap` feature needs Rust 1.85, so the MSRV CI job leaves it out. `tpt-av-audio-ffi`
  always enables `clap`, so the MSRV job leaves it out too.

### Changed
- Licensing stays **dual MIT / Apache-2.0** across the pivot (overriding
  spec2's "pure MIT" wording); root `Cargo.toml` and all crates carry
  `license = "MIT OR Apache-2.0"`.
- README and QUICKSTART rewritten for the library-not-app model.
- **Dropped `hound`**, the only Apache-2.0-only crate (no MIT alternative)
  anywhere in the dependency tree: replaced with a small in-house WAV
  reader/writer (`tpt-av-audio-utils::wav`) covering the same 8/16/24/32-bit
  int and float formats. `deny.toml` now excludes bare `Apache-2.0` from the
  license allow list, so a future Apache-2.0-only crate fails CI instead of
  slipping in silently; dual `MIT OR Apache-2.0` crates are unaffected.
- Removed the unused `log` dependency from `tpt-av-audio-io`.

### Fixed
- 24-bit WAV decoding (the no-`cadence` fallback path) scaled samples by
  2^31 instead of 2^23, quantizing 24-bit audio down to about 1/256th of
  full scale. Pre-existing under `hound` too (it also returns the raw
  24-bit magnitude, not the full `i32` range); found and fixed while
  replacing `hound`, with a new regression test in `tpt-av-audio-core::decode`.
- `cargo deny check bans` failed in CI with `wildcard` errors: the
  `tpt-av-cadence-*` git dependencies had no version requirement, which
  cargo-deny treats as a wildcard (`allow-wildcard-paths` only covers path
  dependencies). They now carry `version = "0.1.0"`; the lock file is unchanged.

### Retired (split into [`tpt-mixer`](https://github.com/tpt-solutions/tpt-mixer))
- `core`, `gui`, `desktop` — the router app (egui UI, presets, i18n,
  diagnostics, update checks).
- `platform-windows`, `platform-linux`, `platform-archon` — superseded by
  the `tpt-av-audio-io` backends.
- `wix/`, `packaging/linux`, `docs/SIGNING.md`, `docs/WEBSITE.md`,
  `QUICKSTART.md` app sections — app-distribution artifacts for a library
  workspace.

### Known limitations
- The workspace builds the `tpt-cadence` codec crates from their git repository when the
  `cadence` feature is on. The published `tpt-av-audio-core` and `tpt-av-audio` use the
  crates.io `tpt-av-cadence-*` 0.1.0 crates instead. `tpt-av-audio-core` builds with
  `--features cadence` against those crates (checked 2026-12-25), but its test suite has only
  been run against the git sources. Without the `cadence` feature, WAV decoding uses the
  built-in fallback.
- PipeWire streams use `pw-cat` subprocesses; the native `pipewire-rs` port is pending.
  Device enumeration uses `pw-dump`.
- The CoreAudio backend (AUHAL) is implemented but not yet verified on macOS hardware.
  The Archon backend is a stub.
- VST3 is not supported (license conflict); `nih-plug` cannot provide
  hosting (it is a plugin *development* framework). CLAP hosting is
  implemented behind the `clap` feature.
- The Archon zero-copy IPC prototype remains blocked on the upstream API.

## [1.0.0] — Router app (archived)

The desktop router release line has moved to its own repository,
[`tpt-mixer`](https://github.com/tpt-solutions/tpt-mixer). Its feature set
(visual routing matrix, per-route gain/mute, per-app volume, presets,
hotplug detection, diagnostics, crash reporting, WiX/MSI and Flatpak
packaging) is preserved there.
