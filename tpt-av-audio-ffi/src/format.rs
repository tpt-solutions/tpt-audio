//! Export format codes. C passes these as `uint32_t`, so any value can arrive.
//! Unknown codes are rejected rather than reinterpreted.

use tpt_av_audio::offline::ExportFormat;

use crate::status::{invalid, Failure};

/// 16-bit PCM WAV.
pub const TPT_AV_FORMAT_PCM16: u32 = 0;
/// 24-bit PCM WAV.
pub const TPT_AV_FORMAT_PCM24: u32 = 1;
/// 32-bit IEEE float WAV.
pub const TPT_AV_FORMAT_FLOAT32: u32 = 2;
/// 16-bit FLAC.
pub const TPT_AV_FORMAT_FLAC16: u32 = 3;
/// 24-bit FLAC.
pub const TPT_AV_FORMAT_FLAC24: u32 = 4;

pub(crate) fn export_format(code: u32) -> Result<ExportFormat, Failure> {
    Ok(match code {
        TPT_AV_FORMAT_PCM16 => ExportFormat::Pcm16,
        TPT_AV_FORMAT_PCM24 => ExportFormat::Pcm24,
        TPT_AV_FORMAT_FLOAT32 => ExportFormat::Float32,
        TPT_AV_FORMAT_FLAC16 => ExportFormat::Flac16,
        TPT_AV_FORMAT_FLAC24 => ExportFormat::Flac24,
        other => return Err(invalid(format!("unknown export format code {other}"))),
    })
}
