//! `Session`: an editable timeline document.

use std::path::PathBuf;

use pyo3::prelude::*;

use tpt_av_audio::core_engine::decode::{decode_file, DecodeRegistry};
use tpt_av_audio::offline::{render_session_to_file, session_problem_counts};
use tpt_av_audio::timeline::{AssetId, AudioAsset, Clip, Session, TrackId};

use crate::errors::{invalid, to_py};
use crate::offline::Format;

/// An editable timeline: tracks, assets, and clips.
#[pyclass(name = "Session", module = "tpt_av_audio")]
pub struct PySession {
    pub(crate) inner: Session,
}

#[pymethods]
impl PySession {
    /// Creates an empty session at `sample_rate` Hz.
    #[new]
    fn new(name: &str, sample_rate: u32) -> PyResult<Self> {
        if sample_rate == 0 {
            return Err(invalid("sample_rate must be greater than 0"));
        }
        Ok(Self {
            inner: Session::new(name, sample_rate),
        })
    }

    /// Loads a session document (JSON) from `path`.
    #[staticmethod]
    fn load(py: Python<'_>, path: PathBuf) -> PyResult<Self> {
        let inner = py.detach(|| Session::load(&path)).map_err(to_py)?;
        Ok(Self { inner })
    }

    /// Saves the session as JSON, stamped with the current format version.
    fn save(&self, py: Python<'_>, path: PathBuf) -> PyResult<()> {
        py.detach(|| self.inner.save(&path)).map_err(to_py)
    }

    /// Adds an empty track and returns its id.
    fn add_track(&mut self, name: &str) -> u64 {
        self.inner.add_track(name).0
    }

    /// Registers an audio file as an asset and returns its id. The file is
    /// decoded once to read its length, rate, and channel count.
    fn add_asset(&mut self, py: Python<'_>, path: PathBuf) -> PyResult<u64> {
        let decoded = py
            .detach(|| decode_file(&DecodeRegistry::with_builtins(), &path))
            .map_err(to_py)?;
        let id = self.inner.register_asset(AudioAsset {
            id: AssetId(0),
            file_path: path,
            duration_frames: decoded.frames(),
            sample_rate: decoded.sample_rate,
            channels: decoded.channels,
        });
        Ok(id.0)
    }

    /// Places a clip of `asset` on `track` and returns its id.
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
        if self.inner.asset(AssetId(asset)).is_none() {
            return Err(to_py(tpt_av_audio::utils::AudioError::AssetNotFound(asset)));
        }
        let clip_id = self.inner.generate_clip_id();
        let track_ref = self
            .inner
            .track_mut(TrackId(track))
            .ok_or_else(|| to_py(tpt_av_audio::utils::AudioError::TrackNotFound(track)))?;
        track_ref.insert_clip(Clip::new(
            clip_id,
            AssetId(asset),
            start_frame,
            duration_frames,
        ));
        Ok(clip_id.0)
    }

    /// The session's length in frames.
    fn duration_frames(&self) -> u64 {
        self.inner.duration_frames()
    }

    /// Returns `(errors, warnings)`: problems a render would hit, and clips
    /// that read past the end of their source.
    fn validate(&self) -> (u32, u32) {
        session_problem_counts(&self.inner)
    }

    /// Renders the session to `path` in `format`. The GIL is released while
    /// rendering, so other Python threads keep running.
    fn render(&self, py: Python<'_>, path: PathBuf, format: Format) -> PyResult<()> {
        let session = &self.inner;
        py.detach(|| render_session_to_file(session, &path, format.to_export()))
            .map_err(to_py)
    }

    fn __repr__(&self) -> String {
        format!(
            "Session(name={:?}, sample_rate={}, frames={})",
            self.inner.name,
            self.inner.sample_rate,
            self.inner.duration_frames()
        )
    }
}
