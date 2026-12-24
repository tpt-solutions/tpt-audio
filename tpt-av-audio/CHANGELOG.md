# Changelog — tpt-av-audio

All notable changes to this crate are documented here. See the
[workspace CHANGELOG](../CHANGELOG.md) for the full cross-crate history
and the versioning scheme (all crates in this workspace share one version
number).

## [0.1.0] — Unreleased

### Added
- Initial release: the one-crate facade over the `tpt-av-audio-*`
  workspace — the `Engine` (timeline state + asset store + decoder
  registry + renderer pre-wired, with blocking and background asset
  loading), `play_file`/`play_file_blocking` one-call playback, and
  `offline::render_session_to_wav`/`render_session_to_wav_opts` (16-bit
  PCM default, 24-bit or 32-bit float via `WavExportFormat`).
- `Engine::apply_edit`/`undo`/`redo`/`can_undo`/`can_redo`
  (`History`-backed, session auto-republished) for undoable edits
  including crossfades.
- `clap` feature: adapts `tpt-av-audio-plugin`'s `HostedPlugin` backends
  onto the engine's `AudioNode` graph via `plugin_bridge::HostedPluginAdapter`.
- `cadence` feature: forwards to `tpt-av-audio-core/cadence` for
  WAV/AIFF/FLAC decoding through the `tpt-cadence` codec suite.

- `tpt-av` command-line tool: `inspect`, `convert`, `validate` (checks unknown assets, missing
  audio files, and clips that read past the end of their source), and `render` (session JSON to
  WAV). `convert` and `render` accept `--format flac16|flac24`.
- FLAC export: `ExportFormat::Flac16` and `Flac24` through `render_session_to_file` and
  `render_with_store_to`, and through the `AudioFileSink` streaming type.
- `session_problem_counts`: the session validation logic, shared by the C ABI and the Python
  bindings.
- Cookbook examples: `cookbook_undo_redo`, `cookbook_offline_export`, `cookbook_session_file`,
  `cookbook_loop_region`, `cookbook_metering`, `cookbook_custom_node`, `cookbook_ducking`,
  `cookbook_waveform_overview`, and `cookbook_clap_host` (needs `--features clap`).

### Fixed
- `Engine::new` and `insert_pcm` accepted invalid input (zero channels, zero buffer size,
  partial frames). They now return `InvalidConfig` errors.

### Changed
- Dropped `hound` (Apache-2.0-only, no MIT alternative) from the offline
  WAV render path in favor of `tpt-av-audio-utils::wav`.
