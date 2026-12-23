//! # tpt-av-audio-io
//!
//! OS audio I/O for the `tpt-av-audio-*` engine: device enumeration, stream
//! management, and the platform backends (WASAPI on Windows, PipeWire on
//! Linux, CoreAudio on macOS, plus a research-gated Archon stub and a
//! dependency-free [`backend::NullBackend`] for tests).
//!
//! Replaces the old router-app `AudioBackend` trait (per-app loopback routes)
//! with the engine-facing surface from spec2 §4.3: [`device::enumerate_devices`],
//! [`stream::OutputStream`], and [`stream::InputStream`].
//!
//! Backend selection: [`backend::default_backend`] picks the platform backend
//! at runtime; `TPT_AUDIO_BACKEND=null` forces the null backend (useful in CI
//! and tests).

// Unsafe code is confined to the WASAPI backend (COM interop) and the CoreAudio
// backend (AudioUnit/HAL FFI and render callbacks); every call site documents
// its invariants. The PipeWire backend is unsafe-free.
#![deny(unsafe_op_in_unsafe_fn)]

pub mod backend;
pub mod device;
pub mod router;
mod rt;
pub mod stream;

// Lock-free sample ring for the CoreAudio backend. Built elsewhere only for its unit tests.
#[cfg(any(target_os = "macos", test))]
pub(crate) mod ring;

pub use backend::{null::NullBackend, AudioBackend};
pub use device::{default_output_device, enumerate_devices, AudioDevice, DeviceId, Direction};
pub use stream::{InputStream, OutputCallback, OutputStream, StreamConfig, StreamHandle};
pub use tpt_av_audio_utils::AudioError;
