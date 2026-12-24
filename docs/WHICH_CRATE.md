# Which crate should I use?

Rust has several audio crates, and they solve different problems. This page
says what tpt-audio is for, and what to use instead when it isn't the right fit.

## Short version

| If you want to... | Use |
| :--- | :--- |
| Play a sound effect or music file in a game or app, with minimal code | [`rodio`](https://crates.io/crates/rodio) |
| Get raw access to audio devices and write your own callback | [`cpal`](https://crates.io/crates/cpal) |
| Decode audio files (MP3, FLAC, WAV, Ogg, and more) without playing them | [`symphonia`](https://crates.io/crates/symphonia) |
| Run a game-audio mixer with tweens, clocks, and spatial sound | [`kira`](https://crates.io/crates/kira) |
| Edit, arrange, and render a non-destructive timeline (clips, fades, crossfades, undo/redo) | **tpt-av-audio** |
| Render a timeline to a WAV file in a build script, batch job, or CI | **tpt-av-audio** (`tpt-av render`, or `render_session_to_wav`) |
| Host CLAP plugins inside your own signal graph | **tpt-av-audio** (`clap` feature) |
| Edit timelines and render from Python (numpy arrays, WAV/FLAC export) | **tpt-av-audio-py** (`tpt_av_audio`, not on crates.io) |
| Use the engine from C, C++, or another language with a C FFI | **tpt-av-audio-ffi** (shared/static library and `tpt_av_audio.h`) |
| Preview a timeline in the browser | **tpt-av-audio-web** (WebAssembly, not published) |

## What tpt-audio is

tpt-audio is an engine library for non-destructive editing and rendering.

- **Clips are references, not edits.** Source files are never changed. Trims,
  splits, fades, loop regions, and automation are metadata on a session.
- **Sessions are JSON.** They can be saved, loaded, diffed, and version-controlled.
- **Rendering works without a device.** Offline export to WAV needs no sound card,
  so it fits servers and CI.
- **The audio path is allocation-free.** The render path avoids allocation,
  locking, and panics. The test suite checks this with a counting allocator.
- **It is early.** Pre-1.0, not yet on crates.io. See [`todo.md`](../todo.md) for
  what is finished and what is open. The OS backends have different maturity:
  WASAPI is verified on Windows hardware; PipeWire capture and playback go through
  `pw-cat`; CoreAudio is not yet verified on macOS hardware.

## Where the others are stronger

- **rodio** is the easiest way to play sounds. If you only need fire-and-forget
  playback, start there.
- **cpal** is the right layer if you are writing your own audio stack, or need
  control over callbacks and buffer sizes that tpt-audio does not expose.
- **symphonia** is a decoding library. Use it when you need decoded samples and
  nothing more. tpt-audio's decoding is narrower: built-in WAV, and AIFF and FLAC
  through the optional `cadence` feature.
- **kira** is built for games: tweens, clocks, and mixer tracks tuned for
  interactive playback. tpt-audio is built for timelines and offline rendering.

## Using them together

tpt-audio does not replace these crates. Its `tpt-av-audio-io` layer talks to the
same OS audio APIs that cpal wraps on Windows (WASAPI) and macOS (CoreAudio), and
it uses `pw-cat` on Linux rather than a PipeWire library. You can also drop a custom
`AudioNode` into the graph. See `tpt-av-audio/examples/cookbook_custom_node.rs`.
