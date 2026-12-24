# Changelog — tpt-av-audio-py

All notable changes to this crate are documented here. See the
[workspace CHANGELOG](../CHANGELOG.md) for the full cross-crate history
and the versioning scheme. This crate is excluded from the Cargo workspace and
is not published to PyPI (`publish = false`).

## [0.1.0] — Unreleased

### Added
- Python module `tpt_av_audio`, built with PyO3 and maturin as one abi3-py39 wheel.
- `Session`: create a session, add tracks, assets, and clips, save, load, validate, and render
  to WAV, FLAC, or float WAV. Render with `session.render(path, tav.Format.FLAC24)`.
- `Engine`: a pull-mode real-time engine. `render()` returns a numpy `float32` block of shape
  `(block_frames, channels)`, or fills an `out=` array. Clip edits, undo, and redo are available.
- `convert()` and `inspect()` for file conversion and file inspection.
- `Format` enum (`PCM16`, `PCM24`, `FLOAT32`, `FLAC16`, `FLAC24`).
- Errors map to Python exceptions: `ValueError` for bad arguments and invalid edits, `KeyError`
  for missing track, clip, or asset ids, `OSError` for file I/O and decode failures, and
  `TpAvError` for anything else.
- The GIL is released during rendering, conversion, and asset decoding.
- Tests: `tests/python`, run with pytest, and a wheel build in CI.

### Known limitations
- FLAC and AIFF decoding (for `inspect` and asset loading) need a build with the `cadence`
  feature. Without it, only WAV decodes.
- An `Engine` is bound to the thread that created it.
- Asset decoding runs on the calling thread and can take a while for long files.
- Not published to PyPI.
