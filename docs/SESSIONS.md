# Session files

A session is the editing state of a project: tracks, clips, assets, and
metadata. It is saved as pretty-printed JSON by `Session::save` and read back
by `Session::load`. The `tpt-av` CLI (`validate`, `render`), the Python
bindings, and the C ABI read and write the same format.

## Why the format is reviewable

- **Plain text.** Sessions are JSON with one field per line, so `git diff`
  shows what changed.
- **Deterministic output.** The same session always serializes to the same
  bytes. A test in `tpt-av-audio-timeline` checks this.
- **Non-destructive.** Clips point at assets by id and hold trims, fades,
  envelopes, and loop regions. Audio files are never written.
- **Versioned.** The top-level `format_version` field says which layout the
  file uses. This build writes version `1` and rejects newer versions.

## Reviewing a session change

```text
git diff -- project/episode.session.json
```

Things to look for:

- `clips` entries: `start_frame` and `duration_frames` show timing edits.
  `fade_in_frames` and `fade_out_frames` show fade edits.
- `assets` entries: `file_path` changes mean a different source file.
- `ids`: the id generators only move forward. Large jumps usually mean many
  edits were made and undone.

## Paths

Asset `file_path` values are stored as given. Save from the project directory,
or use relative paths, so the session opens on another machine. The CLI resolves
asset paths against the current directory.

## Compatibility

| Format version | Written by | Notes |
| :--- | :--- | :--- |
| (no field) | Pre-release builds | Loads as version 1. |
| `1` | This build | Current. |

`Session::load` rejects version `0` and any version newer than this build
supports. Upgrade `tpt-av-audio-timeline` to open a newer file.

A change that old readers would misread bumps `format_version`. Changes that
are safe for old readers (new optional fields with defaults) keep the version.
