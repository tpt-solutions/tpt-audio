//! `Engine`: the real-time engine in pull mode.
//!
//! Call `render()` once per block from your own loop. It returns a numpy
//! `float32` array of shape `(block_frames, channels)`. Pass `out=` to reuse
//! one array across blocks. Edits and asset loads run on the calling thread
//! and are not meant to race with `render()`.

use std::path::PathBuf;

use numpy::{PyArray2, PyArrayMethods, PyUntypedArrayMethods};
use pyo3::prelude::*;

use tpt_av_audio::core_engine::decode::{decode_file, DecodeRegistry};
use tpt_av_audio::core_engine::AssetPcm;
use tpt_av_audio::timeline::{
    AssetId, Clip, ClipId, InsertClipEdit, MoveClipEdit, RemoveClipEdit, TrackId,
};
use tpt_av_audio::utils::{AudioBuffer, AudioError};
use tpt_av_audio::Engine;

use crate::errors::{invalid, to_py};
use crate::session::PySession;

/// A real-time engine over a copy of a session.
/// It is bound to the thread that created it, like the C handle: it must not
/// be shared across threads without external locking.
#[pyclass(name = "Engine", module = "tpt_av_audio", unsendable)]
pub struct PyEngine {
    engine: Engine,
    scratch: AudioBuffer,
    block_frames: usize,
    channels: u16,
}

#[pymethods]
impl PyEngine {
    /// Creates an engine over a copy of `session`. Every asset in the session
    /// is decoded now, which can take a while for long files.
    #[new]
    fn new(
        py: Python<'_>,
        session: &PySession,
        block_frames: usize,
        channels: u16,
    ) -> PyResult<Self> {
        if block_frames == 0 {
            return Err(invalid("block_frames must be greater than 0"));
        }
        let session = session.inner.clone();
        let engine = py
            .detach(move || -> Result<Engine, AudioError> {
                let engine = Engine::new(session.clone(), block_frames, channels)?;
                let registry = DecodeRegistry::with_builtins();
                for asset in &session.assets {
                    let decoded = decode_file(&registry, &asset.file_path)?;
                    engine.store().insert(
                        asset.id,
                        AssetPcm {
                            sample_rate: decoded.sample_rate,
                            channels: decoded.channels,
                            data: decoded.data,
                        },
                    );
                }
                Ok(engine)
            })
            .map_err(to_py)?;
        Ok(Self {
            engine,
            scratch: AudioBuffer::new(block_frames, channels),
            block_frames,
            channels,
        })
    }

    /// Frames per `render()` block.
    #[getter]
    fn block_frames(&self) -> usize {
        self.block_frames
    }

    /// Interleaved channel count.
    #[getter]
    fn channels(&self) -> u16 {
        self.channels
    }

    /// Decodes an audio file as a new asset and returns its id.
    fn load_asset(&mut self, py: Python<'_>, path: PathBuf) -> PyResult<u64> {
        let engine = &mut self.engine;
        let id = py.detach(|| engine.load_asset(&path)).map_err(to_py)?;
        Ok(id.0)
    }

    /// Places a clip of `asset` on `track` as one undoable edit.
    fn add_clip(
        &mut self,
        track: u64,
        asset: u64,
        start_frame: u64,
        duration_frames: u64,
    ) -> PyResult<u64> {
        if duration_frames == 0 {
            return Err(invalid("duration_frames must be greater than 0"));
        }
        // Mint the clip id on a snapshot, then publish it so the counter persists.
        let mut session = self.engine.session();
        if session.asset(AssetId(asset)).is_none() {
            return Err(to_py(AudioError::AssetNotFound(asset)));
        }
        let clip_id = session.generate_clip_id();
        self.engine.set_session(session);
        let clip = Clip::new(clip_id, AssetId(asset), start_frame, duration_frames);
        self.engine
            .apply_edit(Box::new(InsertClipEdit::new(TrackId(track), clip)))
            .map_err(to_py)?;
        Ok(clip_id.0)
    }

    /// Moves a clip to `to_frame` on its track, as one undoable edit.
    fn move_clip(&mut self, track: u64, clip: u64, to_frame: u64) -> PyResult<()> {
        let edit = MoveClipEdit::new(TrackId(track), ClipId(clip), to_frame);
        self.engine.apply_edit(Box::new(edit)).map_err(to_py)
    }

    /// Removes a clip from its track, as one undoable edit.
    fn remove_clip(&mut self, track: u64, clip: u64) -> PyResult<()> {
        let edit = RemoveClipEdit::new(TrackId(track), ClipId(clip));
        self.engine.apply_edit(Box::new(edit)).map_err(to_py)
    }

    /// Undoes the last edit. Returns False when there was nothing to undo.
    fn undo(&mut self) -> PyResult<bool> {
        self.engine.undo().map_err(to_py)
    }

    /// Redoes the last undone edit. Returns False when there was nothing to redo.
    fn redo(&mut self) -> PyResult<bool> {
        self.engine.redo().map_err(to_py)
    }

    /// Whether an undo is available.
    fn can_undo(&self) -> bool {
        self.engine.can_undo()
    }

    /// Whether a redo is available.
    fn can_redo(&self) -> bool {
        self.engine.can_redo()
    }

    /// Moves the playhead to `frame`.
    fn seek(&mut self, frame: u64) {
        self.engine.seek(frame);
    }

    /// The playhead position in frames.
    fn position(&self) -> u64 {
        self.engine.position()
    }

    /// Saves the engine's current session as JSON.
    fn save(&self, py: Python<'_>, path: PathBuf) -> PyResult<()> {
        let session = self.engine.session();
        py.detach(|| session.save(&path)).map_err(to_py)
    }

    /// Renders the next block. Returns a float32 array of shape
    /// `(block_frames, channels)`, or fills `out` and returns it when given.
    #[pyo3(signature = (out=None))]
    fn render<'py>(
        &mut self,
        py: Python<'py>,
        out: Option<Bound<'py, PyArray2<f32>>>,
    ) -> PyResult<Bound<'py, PyArray2<f32>>> {
        let shape = (self.block_frames, usize::from(self.channels));
        let target = match out {
            Some(array) => {
                if array.shape() != [shape.0, shape.1] {
                    return Err(invalid(format!(
                        "out must have shape ({}, {}), got {:?}",
                        shape.0,
                        shape.1,
                        array.shape()
                    )));
                }
                array
            }
            None => PyArray2::<f32>::zeros(py, shape, false),
        };
        {
            let engine = &mut self.engine;
            let scratch = &mut self.scratch;
            py.detach(|| engine.render(scratch)).map_err(to_py)?;
        }
        let mut guard = target.readwrite();
        let destination = guard
            .as_slice_mut()
            .map_err(|e| invalid(format!("out must be C-contiguous: {e}")))?;
        destination.copy_from_slice(&self.scratch.data);
        Ok(target)
    }
}
