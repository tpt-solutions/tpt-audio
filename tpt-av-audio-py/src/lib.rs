//! Python bindings for the tpt-audio engine.
//!
//! ```python
//! import tpt_av_audio as tav
//!
//! session = tav.Session("demo", 48_000)
//! track = session.add_track("lead")
//! asset = session.add_asset("vocal.wav")
//! session.add_clip(track, asset, 0, 48_000)
//! session.render("mix.flac", tav.Format.FLAC24)
//!
//! engine = tav.Engine(session, block_frames=256, channels=2)
//! block = engine.render()  # numpy float32, shape (256, 2)
//! ```

use pyo3::prelude::*;
use pyo3::wrap_pyfunction;

mod engine;
mod errors;
mod offline;
mod session;

use errors::TpAvError;

#[pymodule]
fn tpt_av_audio(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<offline::Format>()?;
    m.add_class::<offline::AudioInfo>()?;
    m.add_class::<session::PySession>()?;
    m.add_class::<engine::PyEngine>()?;
    m.add_function(wrap_pyfunction!(offline::inspect, m)?)?;
    m.add_function(wrap_pyfunction!(offline::convert, m)?)?;
    m.add("TpAvError", m.py().get_type::<TpAvError>())?;
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    Ok(())
}
