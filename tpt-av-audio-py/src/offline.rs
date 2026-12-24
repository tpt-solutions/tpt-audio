//! Export formats, file inspection, and file conversion.

use std::path::PathBuf;

use pyo3::prelude::*;

use tpt_av_audio::core_engine::decode::{decode_file, DecodeRegistry};
use tpt_av_audio::offline::{AudioFileSink, ExportFormat};

use crate::errors::to_py;

/// An output format for rendering and conversion.
#[pyclass(
    name = "Format",
    module = "tpt_av_audio",
    eq,
    eq_int,
    hash,
    frozen,
    from_py_object
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[allow(non_camel_case_types)]
pub enum Format {
    /// 16-bit PCM WAV.
    PCM16,
    /// 24-bit PCM WAV.
    PCM24,
    /// 32-bit IEEE float WAV.
    FLOAT32,
    /// 16-bit FLAC (lossless).
    FLAC16,
    /// 24-bit FLAC (lossless).
    FLAC24,
}

impl Format {
    pub(crate) fn to_export(self) -> ExportFormat {
        match self {
            Format::PCM16 => ExportFormat::Pcm16,
            Format::PCM24 => ExportFormat::Pcm24,
            Format::FLOAT32 => ExportFormat::Float32,
            Format::FLAC16 => ExportFormat::Flac16,
            Format::FLAC24 => ExportFormat::Flac24,
        }
    }
}

/// What `inspect` reports about a decodable audio file.
#[pyclass(
    name = "AudioInfo",
    module = "tpt_av_audio",
    eq,
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioInfo {
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Interleaved channel count.
    pub channels: u16,
    /// Length in frames (samples per channel).
    pub frames: u64,
}

#[pymethods]
impl AudioInfo {
    /// Builds an info record, mostly for comparisons in tests and tooling.
    #[new]
    fn new(sample_rate: u32, channels: u16, frames: u64) -> Self {
        Self {
            sample_rate,
            channels,
            frames,
        }
    }

    fn __repr__(&self) -> String {
        format!(
            "AudioInfo(sample_rate={}, channels={}, frames={})",
            self.sample_rate, self.channels, self.frames
        )
    }
}

/// Decodes `path` and reports its rate, channel count, and length.
///
/// WAV always decodes. AIFF and FLAC need a build with the `cadence` feature.
#[pyfunction]
pub fn inspect(py: Python<'_>, path: PathBuf) -> PyResult<AudioInfo> {
    let decoded = py
        .detach(|| decode_file(&DecodeRegistry::with_builtins(), &path))
        .map_err(to_py)?;
    Ok(AudioInfo {
        sample_rate: decoded.sample_rate,
        channels: decoded.channels,
        frames: decoded.frames(),
    })
}

/// Decodes `input` and writes it to `output` in `format`.
#[pyfunction]
pub fn convert(py: Python<'_>, input: PathBuf, output: PathBuf, format: Format) -> PyResult<()> {
    py.detach(|| -> Result<(), tpt_av_audio::utils::AudioError> {
        let decoded = decode_file(&DecodeRegistry::with_builtins(), &input)?;
        let mut sink = AudioFileSink::create(
            &output,
            format.to_export(),
            decoded.channels,
            decoded.sample_rate,
            decoded.frames(),
        )?;
        sink.write(&decoded.data)?;
        sink.finish()
    })
    .map_err(to_py)
}
