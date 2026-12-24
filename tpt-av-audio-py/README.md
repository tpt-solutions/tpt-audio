# tpt-av-audio (Python)

Python bindings for the tpt-audio engine. The import name is `tpt_av_audio`.

- **`Session`:** an editable timeline. Add tracks, assets, and clips. Save,
  load, validate, and render to WAV, FLAC, or float WAV.
- **`Engine`:** the real-time engine in pull mode. Call `render()` once per
  block to get a numpy `float32` array of shape `(block_frames, channels)`.
  Pass `out=` to reuse one array across blocks. Clip edits, undo, and redo
  are available.
- **`convert()` and `inspect()`:** file conversion and file inspection.

```python
import numpy as np
import tpt_av_audio as tav

session = tav.Session("demo", 48_000)
track = session.add_track("lead")
asset = session.add_asset("vocal.wav")
session.add_clip(track, asset, 0, 48_000)
session.render("mix.flac", tav.Format.FLAC24)

engine = tav.Engine(session, block_frames=256, channels=2)
out = np.empty((256, 2), dtype=np.float32)
engine.render(out=out)
```

## Behaviour

- `render` on a `Session`, `convert`, and the engine's asset decoding release
  the GIL, so other Python threads keep running during them.
- `Engine` is bound to the thread that created it, like the C handle.
  Do not use it from several threads at once.
- Asset decoding happens on the calling thread. It can take a while for long
  files.
- Errors map to Python exceptions: bad arguments and invalid edits raise
  `ValueError`, missing track, clip, or asset ids raise `KeyError`, and file
  I/O and decode failures raise `OSError`. Anything else raises
  `TpAvError`.
- FLAC and AIFF decoding (for `inspect` and for loading assets) need a build
  with the `cadence` feature. Without it, only WAV decodes.

## Building and testing

This crate is built with [maturin](https://www.maturin.rs/) and is excluded
from the main Cargo workspace.

```sh
cd tpt-av-audio-py
python -m venv .venv && . .venv/bin/activate   # Windows: .venv\Scripts\activate
pip install maturin numpy pytest
maturin build --release -o dist                 # abi3 wheel for Python 3.9+
pip install dist/*.whl
pytest tests/python
```

For a development install, `maturin develop --release` builds and installs
in one step.

## Scope

Publishing to PyPI is not part of this crate yet. The wheel is built and
tested locally and in CI.
