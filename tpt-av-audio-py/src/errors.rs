//! Maps engine errors onto Python exceptions.
//!
//! - bad arguments and invalid edits → `ValueError`
//! - missing track, clip, or asset ids → `KeyError`
//! - file I/O and decode failures → `OSError`
//! - anything else → `TpAvError`, the package's base exception

use pyo3::create_exception;
use pyo3::exceptions::{PyException, PyKeyError, PyOSError, PyValueError};
use pyo3::PyErr;

use tpt_av_audio::utils::AudioError;

create_exception!(
    tpt_av_audio,
    TpAvError,
    PyException,
    "Base class for engine failures without a more specific exception."
);

pub fn invalid(message: impl Into<String>) -> PyErr {
    PyValueError::new_err(message.into())
}

pub fn to_py(error: AudioError) -> PyErr {
    match error {
        AudioError::InvalidConfig(m) | AudioError::InvalidEdit(m) => invalid(m),
        AudioError::BufferTooSmall { .. } => invalid(error.to_string()),
        AudioError::TrackNotFound(_)
        | AudioError::ClipNotFound(_)
        | AudioError::AssetNotFound(_) => PyKeyError::new_err(error.to_string()),
        AudioError::Io(_) | AudioError::Decode(_) => PyOSError::new_err(error.to_string()),
        AudioError::Unsupported(_) | AudioError::Backend(_) | AudioError::DeviceNotFound(_) => {
            TpAvError::new_err(error.to_string())
        }
    }
}
