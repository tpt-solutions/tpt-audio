# tpt-audio

[![CI](https://github.com/tpt-solutions/tpt-audio/actions/workflows/ci.yml/badge.svg)](https://github.com/tpt-solutions/tpt-audio/actions/workflows/ci.yml)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![Rust 1.75+](https://img.shields.io/badge/rust-1.75%2B-orange.svg)](https://www.rust-lang.org)

**A memory-safe, real-time, non-destructive audio processing engine with hardware I/O. The brain of the TPT AV audio stack.**

**Status:** Early-stage / Pre-1.0
**Ecosystem:** [TPT Solutions Open Source](https://opensource.tptsolutions.co.nz/)

---

> **Pivot note:** this repository previously housed a *router/mixer desktop
> app* (per-app audio routing with `core`/`gui`/`desktop`/`platform-*`
> crates). It has pivoted into the `tpt-av-audio-*` **engine library
> workspace** described in `spec2.txt`. The old app has been split out into
> its own repository, [`tpt-mixer`](https://github.com/tpt-solutions/tpt-mixer).

---

## What it is

`tpt-audio` is the **audio processing layer** of the TPT AV Stack. It
provides the foundational crates for building non-destructive audio
editors, DAWs, podcast tools, and game-audio middleware on top of raw PCM
from [`tpt-cadence`](https://github.com/tpt-solutions/tpt-cadence).

Decoding can run on the [`tpt-cadence`](https://github.com/tpt-solutions/tpt-cadence)
codec suite (pure Rust, MIT OR Apache-2.0): build with
`--features tpt-av-audio/cadence` to enable WAV/AIFF/FLAC via cadence's
real-time-safe decoders. It is opt-in: without the feature, WAV decoding uses
a built-in, dependency-free decoder. The workspace still lists tpt-cadence as a
git dependency, so cargo fetches it from GitHub even with the feature off; this
goes away once the cadence crates are published to crates.io.

Plugin hosting supports [CLAP](https://cleveraudio.org/) via
[`clack-host`](https://github.com/prokopyl/clack) (crates.io, MIT OR
Apache-2.0): build with `--features tpt-av-audio/clap` to load `.clap`
bundles as `AudioNode`s in the graph. VST3 is not supported — the Steinberg
VST3 SDK is GPLv3-or-proprietary dual-licensed, which conflicts with this
workspace's MIT/Apache-2.0-only dependency policy.

The `clap` feature and `tpt-av-audio-ffi` need Rust 1.85 or newer (`clack-host`'s minimum). The rest
of the workspace builds on Rust 1.75.

Core tenets:

1. **Strictly non-destructive** — source files are never mutated; clips are
   metadata references (trim, split, fade, automate) over `AudioAsset`s.
2. **Real-time safe** — the audio path is allocation-free, lock-free, and
   panic-free, enforced by an allocation-counting test
   (`tpt-av-audio-core/tests/rt_safety.rs`) and the shared
   [`tpt-av-test`](https://github.com/tpt-solutions/tpt-av-test) harness
   (`tpt-av-audio-core/tests/real_time_harness.rs`).
3. **Clean thread boundaries** — Main Thread mutates state and decodes;
   Audio Thread only reads lock-free snapshots and mixes.
4. **Permissive-only, audited dependencies** — `cargo-deny` in CI denies
   GPL/LGPL/AGPL/MPL, RustSec advisories, and non-crates.io sources.
5. **Composable crates** — start with the one-crate facade or pick individual layers.

## Ecosystem

```text
tpt-cadence (decodes audio files → raw PCM f32)        [external]
        ↓
tpt-av-audio-timeline (non-destructive edit state)
        ↓
tpt-av-audio-core (real-time mixer graph, envelopes, effects)
        ↓
tpt-av-audio-io (routes the final buffer to OS audio hardware)
```

| Crate | Role |
| :--- | :--- |
| [`tpt-av-audio`](tpt-av-audio) | **Start here** — one-crate facade: `Engine`, one-call playback/offline render |
| [`tpt-av-audio-utils`](tpt-av-audio-utils) | Shared types: samples, interleaved `AudioBuffer` (with peak/RMS meters), time math, `AudioError` |
| [`tpt-av-audio-timeline`](tpt-av-audio-timeline) | Pure data model: `Session`/`Track`/`Clip`/`Envelope`, undoable edits, `Session::save`/`load` JSON documents |
| [`tpt-av-audio-core`](tpt-av-audio-core) | Real-time engine: `AudioGraph`, `TrackMixer`, `TimelineRenderer`, DSP, lock-free `TimelineState`, asset caches, cadence-backed decoding |
| [`tpt-av-audio-io`](tpt-av-audio-io) | OS I/O: device enumeration + streams; WASAPI (Windows), PipeWire (Linux, `pw-dump` + `pw-cat` streams), CoreAudio (AUHAL, not yet verified on macOS hardware), Archon (research) |
| [`tpt-av-audio-plugin`](tpt-av-audio-plugin) | Hosting foundation: parameters, envelope-driven automation, buses, side-chaining, CLAP hosting via `clack-host` (`clap` feature; VST3 will not be supported — license conflict) |
| [`tpt-av-audio-ffi`](tpt-av-audio-ffi) | C ABI: a `cdylib`/`staticlib` and `tpt_av_audio.h` covering sessions, offline convert/inspect, the pull-model engine, overviews, decode workers, and CLAP plugins. Not published. |
| [`tpt-av-audio-py`](tpt-av-audio-py) | Python bindings (`import tpt_av_audio`): `Session`, a pull-mode `Engine` returning numpy blocks, `convert`, `inspect`. Built with maturin; not on PyPI. |
| [`tpt-av-audio-web`](tpt-av-audio-web) | Browser preview: the engine compiled to WebAssembly, with an AudioWorklet and a timeline UI. Not published. |

## Quickstart

Add the facade:

```bash
cargo add tpt-av-audio
```

```rust
use tpt_av_audio::{Engine, Session};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut engine = Engine::new(Session::new("demo", 48_000), 512, 2)?;
    let voice = engine.load_asset("voice.wav")?;   // decode + cache + register

    let mut session = engine.session();
    let track = session.add_track("vocals");
    let clip = tpt_av_audio::Clip::new(session.generate_clip_id(), voice, 0, 48_000);
    session.track_mut(track).unwrap().insert_clip(clip);
    engine.set_session(session);

    let mut out = tpt_av_audio::AudioBuffer::new(512, 2);
    engine.render(&mut out)?;                      // 512 mixed frames, RT-safe
    Ok(())
}
```

More:

```bash
cargo test --all

# Render the bundled demo timeline to a WAV (offline, no audio device):
cargo run -p tpt-av-audio-core --example headless_render -- \
    tpt-av-audio-core/examples/podcast_demo.json demo.wav

# Play a WAV through the timeline engine (live OS backend):
cargo run -p tpt-av-audio-core --example simple_player -- demo.wav

# The smallest possible programs, using the facade:
cargo run -p tpt-av-audio --example play_file -- demo.wav
cargo run -p tpt-av-audio --example hello_render
```

See [QUICKSTART.md](QUICKSTART.md) for the full walkthrough. The C, Python, and
browser bindings each have their own README (`tpt-av-audio-ffi`, `tpt-av-audio-py`,
`tpt-av-audio-web`). For the crates.io release plan, see [PUBLISH.md](PUBLISH.md).
[docs/WHICH_CRATE.md](docs/WHICH_CRATE.md) covers whether this fits you or whether
rodio, cpal, symphonia, or kira is the better choice. The `tpt-av` command-line tool
(`cargo run -p tpt-av-audio --bin tpt-av -- <command>`) covers `inspect`, `convert`,
`validate`, and `render`; it prints usage when given bad arguments. To report issues or request
features, see [CONTRIBUTING.md](CONTRIBUTING.md).

## License

Dual-licensed under [MIT](LICENSE-MIT) OR [Apache-2.0](LICENSE-APACHE).
Pull requests are not accepted; please open an issue instead (see
[CONTRIBUTING.md](CONTRIBUTING.md)).
