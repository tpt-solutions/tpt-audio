# Changelog — tpt-av-audio-utils

All notable changes to this crate are documented here. See the
[workspace CHANGELOG](../CHANGELOG.md) for the full cross-crate history
and the versioning scheme (all crates in this workspace share one version
number).

## [0.1.0] — 2026-12-25

### Added
- `flac`: a dependency-free FLAC encoder for 16- and 24-bit PCM, 1 to 8 channels. Frames use
  constant, verbatim, or fixed-predictor subframes with Rice coding. STREAMINFO's MD5 is left
  zero. Verified with ffmpeg.
- `wav`: RF64 output (`Container::Rf64`) for files over 4 GiB, and reading of
  `WAVE_FORMAT_EXTENSIBLE` headers (tag `0xFFFE`, common in DAW output).
- Initial release as part of the `tpt-av-audio-*` engine workspace pivot:
  `Sample` conversions (`f32`/`i16`/`u8`/`i32`) with `convert_to_f32`/
  `convert_from_f32` slice helpers, the canonical interleaved
  `AudioBuffer` (`mix`, `apply_gain`, per-channel read/write,
  `peak`/`rms`/`combined_peak` metering), frame/second/millisecond time
  math with saturating arithmetic, and the shared `AudioError` enum.
- `wav`: a minimal, dependency-free RIFF/WAVE reader and writer (8/16/24/
  32-bit integer PCM, 32-bit IEEE float), added to replace `hound` — see
  the workspace CHANGELOG for why.

### Changed
- `wav::WavWriter::finalize` returns the inner writer (`Result<W, AudioError>`, was
  `Result<(), AudioError>`), so an in-memory buffer can be recovered. Callers that ignored the
  value need `.map(|_| ())`.
- `WavReader::duration()` returns `u64` (was `u32`), so long files do not overflow.

### Fixed
- Writes past the RIFF 4 GiB limit wrote a corrupt header. They now return an error, and RF64
  output (above) handles those files.
