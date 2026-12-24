//! Offline work on files, with no session document: convert and inspect.

use std::ffi::c_char;
use std::path::Path;

use tpt_av_audio::core_engine::decode::{decode_file, DecodeRegistry};
use tpt_av_audio::offline::AudioFileSink;

use crate::format::export_format;
use crate::status::{check_out, guard, str_arg, TpAvStatus};

/// What `tpt_av_inspect` reports about a decodable audio file.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TpAvAudioInfo {
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Interleaved channel count.
    pub channels: u16,
    /// Length in frames (samples per channel).
    pub frames: u64,
}

/// Decodes `input` and writes it to `output` in the given format.
///
/// # Safety
///
/// `input` and `output` must be NUL-terminated UTF-8 paths.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_convert(
    input: *const c_char,
    output: *const c_char,
    format: u32,
) -> TpAvStatus {
    guard(|| {
        // SAFETY: forwarded from this function's contract.
        let input = unsafe { str_arg(input, "input")? };
        let output = unsafe { str_arg(output, "output")? };
        let format = export_format(format)?;
        let decoded = decode_file(&DecodeRegistry::with_builtins(), Path::new(input))?;
        let mut sink = AudioFileSink::create(
            Path::new(output),
            format,
            decoded.channels,
            decoded.sample_rate,
            decoded.frames(),
        )?;
        sink.write(&decoded.data)?;
        sink.finish()?;
        Ok(())
    })
}

/// Decodes `path` and writes its rate, channel count, and length to `out`.
///
/// # Safety
///
/// `path` must be a NUL-terminated UTF-8 path, and `out` writable.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_inspect(
    path: *const c_char,
    out: *mut TpAvAudioInfo,
) -> TpAvStatus {
    guard(|| {
        check_out(out, "out")?;
        // SAFETY: forwarded from this function's contract.
        let path = unsafe { str_arg(path, "path")? };
        let decoded = decode_file(&DecodeRegistry::with_builtins(), Path::new(path))?;
        let info = TpAvAudioInfo {
            sample_rate: decoded.sample_rate,
            channels: decoded.channels,
            frames: decoded.frames(),
        };
        // SAFETY: `out` was checked for null.
        unsafe { out.write(info) };
        Ok(())
    })
}
