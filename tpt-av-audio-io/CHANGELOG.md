# Changelog — tpt-av-audio-io

All notable changes to this crate are documented here. See the
[workspace CHANGELOG](../CHANGELOG.md) for the full cross-crate history
and the versioning scheme (all crates in this workspace share one version
number).

## [0.1.0] — Unreleased

### Added
- CoreAudio backend (macOS): AUHAL playback and capture with HAL device enumeration, replacing the stub. Uses a lock-free `SampleRing` between the driver thread and the audio callback. Type-checked and clippy-clean for `x86_64-apple-darwin`; not yet run on macOS hardware.
- Initial release as part of the `tpt-av-audio-*` engine workspace pivot,
  implementing the spec2 §4.3 surface (`AudioDevice`, streams,
  `enumerate_devices()`):
  - WASAPI backend (Windows), ported from the old `platform-windows`
    crate: shared-mode render/capture, `AUTOCONVERTPCM` format
    adaptation, loopback capture of output devices, lazy per-thread COM
    init. Verified live on Windows hardware.
  - PipeWire backend (Linux), ported from `platform-linux`: device
    enumeration via `pw-dump`, plus playback/capture through `pw-cat`
    raw f32 pipes (`PwCatWriter`/`PwCatReader`). A native `pipewire-rs`
    port remains the future upgrade.
  - CoreAudio backend (macOS): a stub in the initial release, replaced by the AUHAL backend above.
  - Archon: research-gated capability-broker stub (upstream API still
    unavailable).
  - `NullBackend`: dependency-free test/CI sink (`TPT_AUDIO_BACKEND=null`).
  - `VirtualRouter`: in-process mixing router (groundwork for a future
    virtual-device core).

- End-to-end PipeWire test (`tests/os_backend.rs`): plays a 440 Hz tone to a null sink and
  records its monitor with `pw-cat`. It runs in the Ubuntu CI job but has not yet run on a
  PipeWire daemon.

### Changed
- Removed the unused `log` dependency (no call sites in this crate).

### Fixed
- PipeWire capture padded with silence on EOF, hiding a dead `pw-cat` or an unplugged device.
  EOF is now an error, reported through `StreamHandle::take_errors`.
