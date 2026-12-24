//! C ABI for the tpt-audio engine.
//!
//! Three parts, each with its own handle type:
//!
//! - **Sessions** ([`session`]): create, load, edit, save, validate, and render
//!   a timeline document. No audio device is needed.
//! - **Offline** ([`offline`]): convert a file to another format and inspect a
//!   file's rate, channels, and length.
//! - **Real-time engine** ([`engine`]): pull model. The caller owns the audio
//!   thread and calls `tpt_av_engine_render` each block.
//!
//! Every fallible call returns a [`TpAvStatus`]. Call
//! `tpt_av_last_error_message` for detail. Every entry point catches panics,
//! so no unwind crosses the boundary. The C header is generated into
//! `include/tpt_av_audio.h` by cbindgen (see `cbindgen.toml`).

#![deny(unsafe_op_in_unsafe_fn)]

pub mod engine;
pub mod format;
pub mod offline;
pub mod session;
pub mod status;

pub use engine::TpAvEngine;
pub use offline::TpAvAudioInfo;
pub use session::TpAvSession;
pub use status::TpAvStatus;
