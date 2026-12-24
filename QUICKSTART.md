# QUICKSTART — tpt-audio engine library

Build and use the `tpt-av-audio-*` engine workspace. The old router desktop
app now lives in its own repository,
[`tpt-mixer`](https://github.com/tpt-solutions/tpt-mixer).

## Requirements

- Rust 1.75+ (edition 2021) for the default build
- Rust 1.85+ for `tpt-av-audio-ffi` and for the `clap` feature (its `clack-host` dependency
  needs a newer compiler)
- Windows: no extra setup (WASAPI backend)
- Linux: PipeWire running, with `pw-dump` for device enumeration and `pw-cat`
  for stream playback and capture (typically `pipewire` + `wireplumber`
  packages, plus `pw-cat` from the PipeWire tools)
- macOS: CoreAudio backend
- No audio device needed for offline rendering or tests (`NullBackend`)

## Build & test

```bash
cargo build --all
cargo test --all
```

The real-time safety audit runs as part of `cargo test`
(`tpt-av-audio-core/tests/rt_safety.rs`) and fails the build if the audio
path ever allocates.

On Linux, `tpt-av-audio-io` has an end-to-end PipeWire test that plays a tone
to a null sink and records it from the sink monitor. It needs a running
PipeWire daemon; it is not yet verified in CI.

## Use as a library

The easy path: one dependency, one struct.

```toml
[dependencies]
tpt-av-audio = "0.1"
```

```rust
use tpt_av_audio::{Engine, Session};

let mut engine = Engine::new(Session::new("demo", 48_000), 512, 2)?;
let voice = engine.load_asset("voice.wav")?;      // decode + cache + register

let mut session = engine.session();
let track = session.add_track("vocals");
let clip = tpt_av_audio::Clip::new(session.generate_clip_id(), voice, 0, 48_000);
session.track_mut(track).unwrap().insert_clip(clip);
engine.set_session(session);

let mut out = tpt_av_audio::AudioBuffer::new(512, 2);
engine.render(&mut out)?;                          // 512 mixed frames, RT-safe
```

One-call helpers: `tpt_av_audio::play_file("song.wav")` (live playback) and
`tpt_av_audio::offline::render_session_to_wav(&session, "mix.wav")`.

Need full control? Add the individual crates — every layer is independently
usable (published names match the directories):

```toml
[dependencies]
tpt-av-audio-utils = "0.1"
tpt-av-audio-timeline = "0.1"
tpt-av-audio-core = "0.1"
tpt-av-audio-io = "0.1"
tpt-av-audio-plugin = "0.1"
```

## Headless rendering (timeline JSON → WAV)

```bash
cargo run -p tpt-av-audio-core --example headless_render -- \
    tpt-av-audio-core/examples/podcast_demo.json demo.wav
```

The JSON is a serialized `tpt_av_audio_timeline::Session`. Asset paths
resolve relative to the JSON file.

## Live playback

```bash
# Play a WAV through the timeline engine:
cargo run -p tpt-av-audio-core --example simple_player -- demo.wav

# Synthesized two-track mix, no file assets needed:
cargo run -p tpt-av-audio-core --example mixer_demo
```

Force the device-free sink (CI, headless machines) with
`TPT_AUDIO_BACKEND=null`.

## Decoding with tpt-cadence

Audio decoding can go through the [`tpt-cadence`](https://github.com/tpt-solutions/tpt-cadence)
codec suite. It is an opt-in feature, and the codec crates are GitHub git
dependencies (no sibling checkout needed):

```bash
cargo test  --all --features tpt-av-audio/cadence   # WAV + AIFF + FLAC via cadence
cargo test  --all                                   # built-in WAV-only decoder
```

Without the feature, AIFF and FLAC are unavailable. Cargo still fetches the
git dependency to resolve the lockfile, so a GitHub fetch happens even with
the feature off.

## CLAP plugin hosting

CLAP plugins can be loaded as nodes in the graph (`ClapPluginNode`, via
`clack-host`). The feature is off by default:

```bash
cargo build --workspace --features tpt-av-audio/clap
cargo run -p tpt-av-audio --example cookbook_clap_host --features clap -- path/to/plugin.clap
```

The loader takes the first plugin in a `.clap` bundle. Plugin discovery uses
`CLAP_PATH` plus the per-OS default search paths. VST3 is not supported: the
Steinberg SDK's GPLv3-or-proprietary license conflicts with this workspace's
MIT/Apache-2.0-only dependency policy.

## C ABI

`tpt-av-audio-ffi` builds a C-callable library. Its header is
`tpt-av-audio-ffi/include/tpt_av_audio.h`, generated with cbindgen.

```bash
cargo build --release -p tpt-av-audio-ffi
```

The C ABI exposes waveform overviews, decode workers, and CLAP plugins.

## License

Dual-licensed MIT OR Apache-2.0. Permissive-only dependency policy,
enforced by `cargo-deny` in CI (`deny.toml`).
