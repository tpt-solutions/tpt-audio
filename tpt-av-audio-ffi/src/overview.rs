//! Waveform overviews: min/max peak buckets for drawing a waveform at any zoom.
//!
//! An overview is built once, from a file here or from an engine asset with
//! `tpt_av_engine_overview`, and then read cheaply. The handle never changes
//! after it is built, so several threads may read one overview at a time.

use std::ffi::c_char;
use std::path::Path;
use std::sync::Arc;

use tpt_av_audio::core_engine::decode::{decode_file, DecodeRegistry};
use tpt_av_audio::core_engine::WaveformOverview;

use crate::status::{
    check_out, free_handle, guard, into_handle, invalid, null_arg, str_arg, Failure, TpAvStatus,
};

/// A waveform overview. Create with `tpt_av_overview_from_file` or
/// `tpt_av_engine_overview`, and release with `tpt_av_overview_free`.
pub enum TpAvOverview {}

/// What `tpt_av_overview_info` reports about an overview.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TpAvOverviewInfo {
    /// Buckets per second of audio, as requested when the overview was built.
    pub buckets_per_second: u32,
    /// Sample rate of the source audio, in Hz.
    pub sample_rate: u32,
    /// Channel count of the source audio.
    pub channels: u16,
    /// Number of buckets. Valid bucket indices are `0..bucket_count`.
    pub bucket_count: u64,
    /// Duration of the source audio, in seconds.
    pub duration_seconds: f64,
}

/// Wraps an overview in a handle. The handle owns one reference to it.
pub(crate) fn overview_handle(overview: Arc<WaveformOverview>) -> *mut TpAvOverview {
    into_handle(overview).cast::<TpAvOverview>()
}

/// Rejects a zero bucket rate, which would make the overview meaningless.
pub(crate) fn check_buckets_per_second(value: u32) -> Result<u32, Failure> {
    if value == 0 {
        Err(invalid("buckets_per_second must be greater than 0"))
    } else {
        Ok(value)
    }
}

/// Borrows an overview handle.
///
/// # Safety
///
/// `p` must be null or a live overview handle from this crate.
unsafe fn overview_ref<'a>(p: *const TpAvOverview) -> Result<&'a WaveformOverview, Failure> {
    if p.is_null() {
        return Err(null_arg("overview"));
    }
    // SAFETY: a non-null handle here is an `Arc<WaveformOverview>` from
    // `overview_handle`, and the caller keeps it live.
    let arc = unsafe { &*p.cast::<Arc<WaveformOverview>>() };
    Ok(arc.as_ref())
}

/// Decodes `path` and builds an overview of it at `buckets_per_second`.
/// Writes the new handle to `out`. Decoding happens now, so call this off the
/// audio thread.
///
/// # Safety
///
/// `path` must be a NUL-terminated UTF-8 path, and `out` writable.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_overview_from_file(
    path: *const c_char,
    buckets_per_second: u32,
    out: *mut *mut TpAvOverview,
) -> TpAvStatus {
    guard(|| {
        check_out(out, "out")?;
        // SAFETY: forwarded from this function's contract.
        let path = unsafe { str_arg(path, "path")? };
        let bps = check_buckets_per_second(buckets_per_second)?;
        let decoded = decode_file(&DecodeRegistry::with_builtins(), Path::new(path))?;
        let overview = WaveformOverview::from_interleaved(
            &decoded.data,
            decoded.channels,
            decoded.sample_rate,
            bps,
        );
        // SAFETY: `out` was checked for null.
        unsafe { out.write(overview_handle(Arc::new(overview))) };
        Ok(())
    })
}

/// Writes the overview's rate, channels, bucket count, and duration to `out`.
///
/// # Safety
///
/// `overview` must be a live handle, and `out` writable.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_overview_info(
    overview: *const TpAvOverview,
    out: *mut TpAvOverviewInfo,
) -> TpAvStatus {
    guard(|| {
        check_out(out, "out")?;
        // SAFETY: forwarded from this function's contract.
        let ov = unsafe { overview_ref(overview)? };
        let info = TpAvOverviewInfo {
            buckets_per_second: ov.buckets_per_second,
            sample_rate: ov.sample_rate(),
            channels: ov.channels(),
            bucket_count: ov.bucket_count() as u64,
            duration_seconds: ov.duration_seconds(),
        };
        // SAFETY: `out` was checked for null.
        unsafe { out.write(info) };
        Ok(())
    })
}

/// Writes the min and max of one bucket. `bucket` must be less than the
/// overview's `bucket_count`; anything else is `InvalidArgument`.
///
/// # Safety
///
/// `overview` must be a live handle, and both outputs writable.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_overview_min_max(
    overview: *const TpAvOverview,
    bucket: u64,
    out_min: *mut f32,
    out_max: *mut f32,
) -> TpAvStatus {
    guard(|| {
        check_out(out_min, "out_min")?;
        check_out(out_max, "out_max")?;
        // SAFETY: forwarded from this function's contract.
        let ov = unsafe { overview_ref(overview)? };
        let count = ov.bucket_count() as u64;
        if bucket >= count {
            return Err(invalid(format!(
                "bucket {bucket} is out of range (overview has {count} buckets)"
            )));
        }
        let (min, max) = ov.min_max(bucket as usize);
        // SAFETY: both outputs were checked for null.
        unsafe {
            out_min.write(min);
            out_max.write(max);
        }
        Ok(())
    })
}

/// Writes the min and max over source frames `[start_frame, end_frame)`. This
/// is the zoom-to-selection query: pass the visible window and draw one line
/// per result. The window is clamped to the overview's range. `end_frame`
/// must not be less than `start_frame`.
///
/// # Safety
///
/// `overview` must be a live handle, and both outputs writable.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_overview_min_max_window(
    overview: *const TpAvOverview,
    start_frame: u64,
    end_frame: u64,
    out_min: *mut f32,
    out_max: *mut f32,
) -> TpAvStatus {
    guard(|| {
        check_out(out_min, "out_min")?;
        check_out(out_max, "out_max")?;
        if end_frame < start_frame {
            return Err(invalid("end_frame must not be less than start_frame"));
        }
        // SAFETY: forwarded from this function's contract.
        let ov = unsafe { overview_ref(overview)? };
        let (min, max) = ov.min_max_window(start_frame, end_frame);
        // SAFETY: both outputs were checked for null.
        unsafe {
            out_min.write(min);
            out_max.write(max);
        }
        Ok(())
    })
}

/// Frees an overview handle. Null is a no-op.
///
/// # Safety
///
/// `overview` must be null or a handle that has not been freed.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_overview_free(overview: *mut TpAvOverview) {
    // SAFETY: forwarded from this function's contract.
    unsafe { free_handle(overview.cast::<Arc<WaveformOverview>>()) };
}
