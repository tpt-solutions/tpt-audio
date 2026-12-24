//! Sessions: create, edit, save, load, validate, and render.
//!
//! A `TpAvSession` is a timeline document. Handles are not thread-safe, so use
//! one handle from one thread at a time.

use std::ffi::c_char;
use std::path::Path;

use tpt_av_audio::core_engine::decode::{decode_file, DecodeRegistry};
use tpt_av_audio::offline::render_session_to_file;
use tpt_av_audio::timeline::{AssetId, AudioAsset, Clip, Session, TrackId};

use crate::format::export_format;
use crate::status::{
    check_out, fail, free_handle, guard, into_handle, invalid, null_arg, str_arg, Failure, Outcome,
    TpAvStatus,
};

/// An editable timeline document. Create with `tpt_av_session_new` or
/// `tpt_av_session_load`, and release with `tpt_av_session_free`.
pub enum TpAvSession {}

/// Borrows a session handle mutably.
///
/// # Safety
///
/// `p` must be null or a live handle from this crate, with no other live
/// borrow of it.
pub(crate) unsafe fn session_mut<'a>(p: *mut TpAvSession) -> Result<&'a mut Session, Failure> {
    if p.is_null() {
        return Err(null_arg("session"));
    }
    // SAFETY: a non-null handle here is a `Session` from `into_handle`, and the
    // caller guarantees exclusive access.
    Ok(unsafe { &mut *p.cast::<Session>() })
}

/// Borrows a session handle immutably.
///
/// # Safety
///
/// `p` must be null or a live handle from this crate that no one is mutating.
pub(crate) unsafe fn session_ref<'a>(p: *const TpAvSession) -> Result<&'a Session, Failure> {
    if p.is_null() {
        return Err(null_arg("session"));
    }
    // SAFETY: see above; the caller keeps the handle live and unmutated.
    Ok(unsafe { &*p.cast::<Session>() })
}

/// Creates an empty session.
///
/// # Safety
///
/// `name` must be a NUL-terminated UTF-8 string, and `out` must be writable.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_session_new(
    name: *const c_char,
    sample_rate: u32,
    out: *mut *mut TpAvSession,
) -> TpAvStatus {
    guard(|| {
        check_out(out, "out")?;
        // SAFETY: forwarded from this function's contract.
        let name = unsafe { str_arg(name, "name")? };
        if sample_rate == 0 {
            return Err(invalid("sample_rate must be greater than 0"));
        }
        let handle = into_handle(Session::new(name, sample_rate)).cast::<TpAvSession>();
        // SAFETY: `out` was checked for null and is writable per the contract.
        unsafe { out.write(handle) };
        Ok(())
    })
}

/// Loads a session document (JSON) from `path`.
///
/// # Safety
///
/// `path` must be a NUL-terminated UTF-8 string, and `out` must be writable.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_session_load(
    path: *const c_char,
    out: *mut *mut TpAvSession,
) -> TpAvStatus {
    guard(|| {
        check_out(out, "out")?;
        // SAFETY: forwarded from this function's contract.
        let path = unsafe { str_arg(path, "path")? };
        let session = Session::load(Path::new(path))?;
        let handle = into_handle(session).cast::<TpAvSession>();
        // SAFETY: `out` was checked for null.
        unsafe { out.write(handle) };
        Ok(())
    })
}

/// Saves the session as pretty JSON, stamped with the current format version.
///
/// # Safety
///
/// `session` must be a live handle, and `path` a NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_session_save(
    session: *const TpAvSession,
    path: *const c_char,
) -> TpAvStatus {
    guard(|| {
        // SAFETY: forwarded from this function's contract.
        let session = unsafe { session_ref(session)? };
        let path = unsafe { str_arg(path, "path")? };
        session.save(Path::new(path))?;
        Ok(())
    })
}

/// Frees a session handle. Null is a no-op.
///
/// # Safety
///
/// `session` must be null or a handle that has not been freed.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_session_free(session: *mut TpAvSession) {
    // SAFETY: forwarded from this function's contract.
    unsafe { free_handle(session.cast::<Session>()) };
}

/// Adds an empty track and writes its id to `out_track`.
///
/// # Safety
///
/// `session` must be a live handle, `name` a NUL-terminated UTF-8 string, and
/// `out_track` writable.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_session_add_track(
    session: *mut TpAvSession,
    name: *const c_char,
    out_track: *mut u64,
) -> TpAvStatus {
    guard(|| {
        check_out(out_track, "out_track")?;
        // SAFETY: forwarded from this function's contract.
        let session = unsafe { session_mut(session)? };
        let name = unsafe { str_arg(name, "name")? };
        let id = session.add_track(name);
        // SAFETY: `out_track` was checked for null.
        unsafe { out_track.write(id.0) };
        Ok(())
    })
}

/// Registers an audio file as an asset. The file is decoded once to read its
/// length, rate, and channel count. Writes the new asset id to `out_asset`.
///
/// # Safety
///
/// `session` must be a live handle, `file_path` a NUL-terminated UTF-8 string,
/// and `out_asset` writable.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_session_add_asset(
    session: *mut TpAvSession,
    file_path: *const c_char,
    out_asset: *mut u64,
) -> TpAvStatus {
    guard(|| {
        check_out(out_asset, "out_asset")?;
        // SAFETY: forwarded from this function's contract.
        let session = unsafe { session_mut(session)? };
        let path = unsafe { str_arg(file_path, "file_path")? };
        let decoded = decode_file(&DecodeRegistry::with_builtins(), Path::new(path))?;
        let id = session.register_asset(AudioAsset {
            id: AssetId(0),
            file_path: path.into(),
            duration_frames: decoded.frames(),
            sample_rate: decoded.sample_rate,
            channels: decoded.channels,
        });
        // SAFETY: `out_asset` was checked for null.
        unsafe { out_asset.write(id.0) };
        Ok(())
    })
}

/// Places a clip of `asset` on `track`, starting at `start_frame` and lasting
/// `duration_frames`. Writes the new clip id to `out_clip`.
///
/// # Safety
///
/// `session` must be a live handle, and `out_clip` writable.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_session_add_clip(
    session: *mut TpAvSession,
    track: u64,
    asset: u64,
    start_frame: u64,
    duration_frames: u64,
    out_clip: *mut u64,
) -> TpAvStatus {
    guard(|| {
        check_out(out_clip, "out_clip")?;
        // SAFETY: forwarded from this function's contract.
        let session = unsafe { session_mut(session)? };
        if duration_frames == 0 {
            return Err(invalid("duration_frames must be greater than 0"));
        }
        if session.asset(AssetId(asset)).is_none() {
            return Err(fail(
                TpAvStatus::NotFound,
                format!("asset {asset} is not in the session"),
            ));
        }
        let clip_id = session.generate_clip_id();
        let track_ref = session.track_mut(TrackId(track)).ok_or_else(|| {
            fail(
                TpAvStatus::NotFound,
                format!("track {track} is not in the session"),
            )
        })?;
        track_ref.insert_clip(Clip::new(
            clip_id,
            AssetId(asset),
            start_frame,
            duration_frames,
        ));
        // SAFETY: `out_clip` was checked for null.
        unsafe { out_clip.write(clip_id.0) };
        Ok(())
    })
}

/// Writes the session's length in frames to `out_frames`.
///
/// # Safety
///
/// `session` must be a live handle, and `out_frames` writable.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_session_duration_frames(
    session: *const TpAvSession,
    out_frames: *mut u64,
) -> TpAvStatus {
    guard(|| {
        check_out(out_frames, "out_frames")?;
        // SAFETY: forwarded from this function's contract.
        let session = unsafe { session_ref(session)? };
        // SAFETY: `out_frames` was checked for null.
        unsafe { out_frames.write(session.duration_frames()) };
        Ok(())
    })
}

/// Counts the problems `tpt_av_session_render` would hit (`out_errors`) and
/// the clips that read past the end of their source (`out_warnings`). Returns
/// `Ok` even when errors are found: the counts are the answer.
///
/// # Safety
///
/// `session` must be a live handle, and both outputs writable.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_session_validate(
    session: *const TpAvSession,
    out_errors: *mut u32,
    out_warnings: *mut u32,
) -> TpAvStatus {
    guard(|| {
        check_out(out_errors, "out_errors")?;
        check_out(out_warnings, "out_warnings")?;
        // SAFETY: forwarded from this function's contract.
        let session = unsafe { session_ref(session)? };
        let (errors, warnings) = validate_counts(session);
        // SAFETY: both outputs were checked for null.
        unsafe {
            out_errors.write(errors);
            out_warnings.write(warnings);
        }
        Ok(())
    })
}

/// Counts (errors, warnings) for a session. Synthetic assets (`scheme://`
/// paths) are not checked on disk, matching the CLI's `validate`.
fn validate_counts(session: &Session) -> (u32, u32) {
    let mut errors = 0u32;
    let mut warnings = 0u32;
    for track in &session.tracks {
        for clip in &track.clips {
            let Some(asset) = session.asset(clip.asset_id) else {
                errors += 1;
                continue;
            };
            let synthetic = asset.file_path.to_string_lossy().contains("://");
            if !synthetic && !asset.file_path.exists() {
                errors += 1;
            }
            if clip.source_offset + clip.duration_frames > asset.duration_frames {
                warnings += 1;
            }
        }
    }
    (errors, warnings)
}

/// Renders the session to `output` in the given format (see `TPT_AV_FORMAT_*`).
///
/// # Safety
///
/// `session` must be a live handle, and `output` a NUL-terminated UTF-8 path.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_session_render(
    session: *const TpAvSession,
    output: *const c_char,
    format: u32,
) -> TpAvStatus {
    guard(|| -> Outcome {
        // SAFETY: forwarded from this function's contract.
        let session = unsafe { session_ref(session)? };
        let output = unsafe { str_arg(output, "output")? };
        let format = export_format(format)?;
        render_session_to_file(session, Path::new(output), format)?;
        Ok(())
    })
}
