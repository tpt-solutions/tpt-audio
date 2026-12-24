# tpt-av-audio-ffi

A C ABI for the tpt-audio engine. It builds as a shared library (`cdylib`), a
static library (`staticlib`), and a C header, `include/tpt_av_audio.h`, which
cbindgen generates from the Rust source.

## What it covers

- **Sessions:** create, load, save, edit tracks, assets, and clips, validate,
  and render a timeline document. No audio device is needed.
- **Offline:** convert a file to another format, and inspect a file's rate,
  channels, and length.
- **Real-time engine (pull model):** you own the audio thread. Each callback
  calls `tpt_av_engine_render` for one block and receives interleaved `f32`
  samples. The render path does not allocate, lock, or touch the disk. Clip
  edits, undo and redo, and asset loading run on your control thread.
- **Background decoding:** `tpt_av_engine_spawn_decode_workers` starts decode
  threads. `tpt_av_engine_queue_asset` then decodes a file off the control
  thread, and `tpt_av_engine_poll_completed` reports finished assets without
  losing any.
- **Waveform overviews:** min/max peak buckets for drawing a waveform at any
  zoom. Build one from a file with `tpt_av_overview_from_file`, or from an
  engine asset with `tpt_av_engine_overview`. Read it with
  `tpt_av_overview_min_max` (one bucket) or `tpt_av_overview_min_max_window`
  (a frame range, for zoom-to-selection).
- **CLAP plugins:** `tpt_av_plugin_scan` lists bundles in the standard
  locations. `tpt_av_plugin_load` loads one. Then set parameters and send note
  events, and call `tpt_av_plugin_process` to run a block through it in place.
  Plugins are standalone handles and are not inserted into an engine's
  timeline. Loading a bundle runs its code, so load only plugins you trust.

Formats are the `TPT_AV_FORMAT_*` constants: PCM16, PCM24, FLOAT32, FLAC16,
and FLAC24. FLAC *inspect* needs the `cadence` feature, because the built-in
decoder reads WAV only.

## Conventions

- Every fallible call returns a `TpAvStatus`. Zero is success. On failure,
  `tpt_av_last_error_message()` returns a message until the next `tpt_av_*`
  call on the same thread.
- Outputs are written through out-parameters. A null out-parameter fails with
  `TpAvStatus_NullArgument`, and no handle is created.
- Handles are opaque. Free each with its `*_free` function. Freeing null is a
  no-op.
- Handles are not thread-safe. Use one handle from one thread at a time. The
  engine's `render` must be called only from the audio thread, and never
  concurrently with edits on the same engine.
- Every entry point catches panics and returns `Panic`. No unwind crosses the
  C boundary.
- IDs (tracks, assets, clips) are `uint64_t`, minted by the library.

## Example

```c
#include <stdio.h>
#include "tpt_av_audio.h"

TpAvSession *session = NULL;
tpt_av_session_new("demo", 48000, &session);

uint64_t track = 0, asset = 0, clip = 0;
tpt_av_session_add_track(session, "lead", &track);
tpt_av_session_add_asset(session, "vocal.wav", &asset);
tpt_av_session_add_clip(session, track, asset, 0, 48000, &clip);

tpt_av_session_render(session, "mix.flac", TPT_AV_FORMAT_FLAC24);

TpAvEngine *engine = NULL;
tpt_av_engine_create(session, 256, 2, &engine);
float block[256 * 2];
if (tpt_av_engine_render(engine, block, 256) != TpAvStatus_Ok) {
    fprintf(stderr, "%s\n", tpt_av_last_error_message());
}

tpt_av_engine_free(engine);
tpt_av_session_free(session);
```

## Building

```sh
cargo build --release -p tpt-av-audio-ffi
# Link against target/release/libtpt_av_audio_ffi.a (or the .so/.dylib/.dll).
```

Regenerate the header after changing any exported signature:

```sh
cbindgen --config tpt-av-audio-ffi/cbindgen.toml --crate tpt-av-audio-ffi \
  --output tpt-av-audio-ffi/include/tpt_av_audio.h
```

CI regenerates the header and fails if the committed copy differs. It also
compiles `tests/c/smoke.c` with the system C compiler on Linux, macOS, and
Windows (MSVC), and runs it.

## Limits

- `tpt_av_session_add_asset` decodes the whole file to learn its length. Large
  files take time.
- `tpt_av_engine_create` decodes every asset in the session before returning.
- The render block size is fixed at creation. `frames` must match it.
- Plugins are not part of the engine's timeline. The engine renders clips, so
  a plugin chain has to be run by the caller, block by block.
- `tpt_av_plugin_process` takes blocks of up to `max_block_frames`, fixed at load.
- Plugin loading is `Other` on failure. The message names the bundle and the
  reason, so read `tpt_av_last_error_message` for detail.
