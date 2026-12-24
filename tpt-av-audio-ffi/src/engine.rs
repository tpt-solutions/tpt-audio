//! The real-time engine, in pull mode.
//!
//! The caller owns the audio thread. Each callback calls
//! `tpt_av_engine_render` with the engine's fixed block size and receives
//! interleaved `f32` samples. The render path does not allocate, take locks,
//! or do file I/O. Edits and asset loads are for the control thread: call
//! them outside the audio callback, and never concurrently with `render` on
//! the same engine.

use std::collections::VecDeque;
use std::ffi::c_char;
use std::path::Path;

use tpt_av_audio::core_engine::decode::{decode_file, DecodeRegistry};
use tpt_av_audio::core_engine::AssetPcm;
use tpt_av_audio::timeline::{
    AssetId, Clip, InsertClipEdit, MoveClipEdit, RemoveClipEdit, TrackId,
};
use tpt_av_audio::utils::AudioBuffer;
use tpt_av_audio::Engine;

use crate::overview::{check_buckets_per_second, overview_handle, TpAvOverview};
use crate::session::{session_ref, TpAvSession};
use crate::status::{
    check_out, fail, free_handle, guard, into_handle, invalid, null_arg, str_arg, Failure, Outcome,
    TpAvStatus,
};

/// A real-time engine. Create with `tpt_av_engine_create`, and release with
/// `tpt_av_engine_free`.
pub enum TpAvEngine {}

/// What the handle really holds: the engine plus the buffer `render` fills.
struct EngineState {
    engine: Engine,
    scratch: AudioBuffer,
    buffer_frames: usize,
    channels: u16,
    /// Asset ids whose background decode finished but were not yet handed to C.
    completed: VecDeque<u64>,
}

/// Borrows an engine handle mutably.
///
/// # Safety
///
/// `p` must be null or a live engine handle, with no other live borrow.
unsafe fn engine_mut<'a>(p: *mut TpAvEngine) -> Result<&'a mut EngineState, Failure> {
    if p.is_null() {
        return Err(null_arg("engine"));
    }
    // SAFETY: a non-null handle here is an `EngineState` from `into_handle`,
    // and the caller guarantees exclusive access.
    Ok(unsafe { &mut *p.cast::<EngineState>() })
}

/// Creates an engine for `session`, with a fixed block of `buffer_frames`
/// frames and `channels` channels. The session's assets are decoded now, so
/// creation can take a while. Do it on the control thread.
///
/// # Safety
///
/// `session` must be a live session handle, and `out` writable.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_engine_create(
    session: *const TpAvSession,
    buffer_frames: u32,
    channels: u16,
    out: *mut *mut TpAvEngine,
) -> TpAvStatus {
    guard(|| {
        check_out(out, "out")?;
        // SAFETY: forwarded from this function's contract.
        let session = unsafe { session_ref(session)? }.clone();
        if buffer_frames == 0 {
            return Err(invalid("buffer_frames must be greater than 0"));
        }
        let engine_frames = usize::try_from(buffer_frames)
            .map_err(|_| invalid("buffer_frames does not fit in usize"))?;
        let engine = Engine::new(session.clone(), engine_frames, channels)?;

        let registry = DecodeRegistry::with_builtins();
        for asset in &session.assets {
            let decoded = decode_file(&registry, &asset.file_path)?;
            engine.store().insert(
                asset.id,
                AssetPcm {
                    sample_rate: decoded.sample_rate,
                    channels: decoded.channels,
                    data: decoded.data,
                },
            );
        }

        let state = EngineState {
            engine,
            scratch: AudioBuffer::new(engine_frames, channels),
            buffer_frames: engine_frames,
            channels,
            completed: VecDeque::new(),
        };
        // SAFETY: `out` was checked for null.
        unsafe { out.write(into_handle(state).cast::<TpAvEngine>()) };
        Ok(())
    })
}

/// Frees an engine handle. Null is a no-op.
///
/// # Safety
///
/// `engine` must be null or a handle that has not been freed, and no thread
/// may be inside a call on it.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_engine_free(engine: *mut TpAvEngine) {
    // SAFETY: forwarded from this function's contract.
    unsafe { free_handle(engine.cast::<EngineState>()) };
}

/// Writes the engine's block size (frames) and channel count.
///
/// # Safety
///
/// `engine` must be a live handle, and both outputs writable.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_engine_geometry(
    engine: *mut TpAvEngine,
    out_frames: *mut u32,
    out_channels: *mut u16,
) -> TpAvStatus {
    guard(|| {
        check_out(out_frames, "out_frames")?;
        check_out(out_channels, "out_channels")?;
        // SAFETY: forwarded from this function's contract.
        let state = unsafe { engine_mut(engine)? };
        // The engine was created from a `usize` that fit in `u32`, so this holds.
        let frames = u32::try_from(state.buffer_frames).unwrap_or(u32::MAX);
        // SAFETY: both outputs were checked for null.
        unsafe {
            out_frames.write(frames);
            out_channels.write(state.channels);
        }
        Ok(())
    })
}

/// Renders the next block into `samples`. The block is `frames` frames of
/// `channels` interleaved `f32` samples, so `samples` must hold
/// `frames * channels` values. `frames` must equal the engine's block size.
///
/// Call this from the audio callback. It does not allocate.
///
/// # Safety
///
/// `engine` must be a live handle used only by this thread, and `samples`
/// must be writable for `frames * channels` values.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_engine_render(
    engine: *mut TpAvEngine,
    samples: *mut f32,
    frames: u32,
) -> TpAvStatus {
    guard(|| -> Outcome {
        // SAFETY: forwarded from this function's contract.
        let state = unsafe { engine_mut(engine)? };
        if samples.is_null() {
            return Err(null_arg("samples"));
        }
        if frames as usize != state.buffer_frames {
            return Err(invalid(format!(
                "frames must equal the engine block size {}",
                state.buffer_frames
            )));
        }
        state.engine.render(&mut state.scratch)?;
        let n = state.buffer_frames * usize::from(state.channels);
        // SAFETY: the caller guarantees `samples` holds `frames * channels` values.
        let out = unsafe { std::slice::from_raw_parts_mut(samples, n) };
        out.copy_from_slice(&state.scratch.data[..n]);
        Ok(())
    })
}

/// Moves the playhead to `frame`.
///
/// # Safety
///
/// `engine` must be a live handle, not in use by a render call.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_engine_seek(engine: *mut TpAvEngine, frame: u64) -> TpAvStatus {
    guard(|| {
        // SAFETY: forwarded from this function's contract.
        let state = unsafe { engine_mut(engine)? };
        state.engine.seek(frame);
        Ok(())
    })
}

/// Writes the playhead position, in frames, to `out_frame`.
///
/// # Safety
///
/// `engine` must be a live handle, and `out_frame` writable.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_engine_position(
    engine: *mut TpAvEngine,
    out_frame: *mut u64,
) -> TpAvStatus {
    guard(|| {
        check_out(out_frame, "out_frame")?;
        // SAFETY: forwarded from this function's contract.
        let state = unsafe { engine_mut(engine)? };
        // SAFETY: `out_frame` was checked for null.
        unsafe { out_frame.write(state.engine.position()) };
        Ok(())
    })
}

/// Loads an audio file as a new asset, decoding it now. Writes the asset id.
///
/// # Safety
///
/// `engine` must be a live handle, `path` a NUL-terminated UTF-8 string, and
/// `out_asset` writable.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_engine_load_asset(
    engine: *mut TpAvEngine,
    path: *const c_char,
    out_asset: *mut u64,
) -> TpAvStatus {
    guard(|| {
        check_out(out_asset, "out_asset")?;
        // SAFETY: forwarded from this function's contract.
        let state = unsafe { engine_mut(engine)? };
        let path = unsafe { str_arg(path, "path")? };
        let id = state.engine.load_asset(Path::new(path))?;
        // SAFETY: `out_asset` was checked for null.
        unsafe { out_asset.write(id.0) };
        Ok(())
    })
}

/// Places a clip of `asset` on `track` as one undoable edit. Writes the new
/// clip id to `out_clip`.
///
/// # Safety
///
/// `engine` must be a live handle used by the control thread, and `out_clip`
/// writable.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_engine_add_clip(
    engine: *mut TpAvEngine,
    track: u64,
    asset: u64,
    start_frame: u64,
    duration_frames: u64,
    out_clip: *mut u64,
) -> TpAvStatus {
    guard(|| {
        check_out(out_clip, "out_clip")?;
        // SAFETY: forwarded from this function's contract.
        let state = unsafe { engine_mut(engine)? };
        if duration_frames == 0 {
            return Err(invalid("duration_frames must be greater than 0"));
        }
        // Mint the id on a snapshot, then publish it so the counter persists.
        let mut session = state.engine.session();
        if session.asset(AssetId(asset)).is_none() {
            return Err(fail(
                TpAvStatus::NotFound,
                format!("asset {asset} is not in the engine session"),
            ));
        }
        let clip_id = session.generate_clip_id();
        state.engine.set_session(session);
        let clip = Clip::new(clip_id, AssetId(asset), start_frame, duration_frames);
        state
            .engine
            .apply_edit(Box::new(InsertClipEdit::new(TrackId(track), clip)))?;
        // SAFETY: `out_clip` was checked for null.
        unsafe { out_clip.write(clip_id.0) };
        Ok(())
    })
}

/// Moves a clip to `to_frame` on its track, as one undoable edit.
///
/// # Safety
///
/// `engine` must be a live handle used by the control thread.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_engine_move_clip(
    engine: *mut TpAvEngine,
    track: u64,
    clip: u64,
    to_frame: u64,
) -> TpAvStatus {
    guard(|| {
        // SAFETY: forwarded from this function's contract.
        let state = unsafe { engine_mut(engine)? };
        let edit = MoveClipEdit::new(
            TrackId(track),
            tpt_av_audio::timeline::ClipId(clip),
            to_frame,
        );
        state.engine.apply_edit(Box::new(edit))?;
        Ok(())
    })
}

/// Removes a clip from its track, as one undoable edit.
///
/// # Safety
///
/// `engine` must be a live handle used by the control thread.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_engine_remove_clip(
    engine: *mut TpAvEngine,
    track: u64,
    clip: u64,
) -> TpAvStatus {
    guard(|| {
        // SAFETY: forwarded from this function's contract.
        let state = unsafe { engine_mut(engine)? };
        let edit = RemoveClipEdit::new(TrackId(track), tpt_av_audio::timeline::ClipId(clip));
        state.engine.apply_edit(Box::new(edit))?;
        Ok(())
    })
}

/// Undoes the most recent edit. `out_undone` is false when there was nothing to undo.
///
/// # Safety
///
/// `engine` must be a live handle used by the control thread, and `out_undone` writable.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_engine_undo(
    engine: *mut TpAvEngine,
    out_undone: *mut bool,
) -> TpAvStatus {
    guard(|| {
        check_out(out_undone, "out_undone")?;
        // SAFETY: forwarded from this function's contract.
        let state = unsafe { engine_mut(engine)? };
        let undone = state.engine.undo()?;
        // SAFETY: `out_undone` was checked for null.
        unsafe { out_undone.write(undone) };
        Ok(())
    })
}

/// Redoes the most recently undone edit. `out_redone` is false when there was nothing to redo.
///
/// # Safety
///
/// `engine` must be a live handle used by the control thread, and `out_redone` writable.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_engine_redo(
    engine: *mut TpAvEngine,
    out_redone: *mut bool,
) -> TpAvStatus {
    guard(|| {
        check_out(out_redone, "out_redone")?;
        // SAFETY: forwarded from this function's contract.
        let state = unsafe { engine_mut(engine)? };
        let redone = state.engine.redo()?;
        // SAFETY: `out_redone` was checked for null.
        unsafe { out_redone.write(redone) };
        Ok(())
    })
}

/// Writes whether an undo is available.
///
/// # Safety
///
/// `engine` must be a live handle, and `out` writable.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_engine_can_undo(
    engine: *mut TpAvEngine,
    out: *mut bool,
) -> TpAvStatus {
    guard(|| {
        check_out(out, "out")?;
        // SAFETY: forwarded from this function's contract.
        let state = unsafe { engine_mut(engine)? };
        // SAFETY: `out` was checked for null.
        unsafe { out.write(state.engine.can_undo()) };
        Ok(())
    })
}

/// Writes whether a redo is available.
///
/// # Safety
///
/// `engine` must be a live handle, and `out` writable.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_engine_can_redo(
    engine: *mut TpAvEngine,
    out: *mut bool,
) -> TpAvStatus {
    guard(|| {
        check_out(out, "out")?;
        // SAFETY: forwarded from this function's contract.
        let state = unsafe { engine_mut(engine)? };
        // SAFETY: `out` was checked for null.
        unsafe { out.write(state.engine.can_redo()) };
        Ok(())
    })
}

/// Saves the engine's current session to `path` as JSON.
///
/// # Safety
///
/// `engine` must be a live handle, and `path` a NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_engine_save_session(
    engine: *mut TpAvEngine,
    path: *const c_char,
) -> TpAvStatus {
    guard(|| {
        // SAFETY: forwarded from this function's contract.
        let state = unsafe { engine_mut(engine)? };
        let path = unsafe { str_arg(path, "path")? };
        state.engine.session().save(Path::new(path))?;
        Ok(())
    })
}

/// Starts `workers` background decode threads for `tpt_av_engine_queue_asset`.
/// Call once, on the control thread. `workers` must be at least 1.
///
/// # Safety
///
/// `engine` must be a live handle used by the control thread.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_engine_spawn_decode_workers(
    engine: *mut TpAvEngine,
    workers: u32,
) -> TpAvStatus {
    guard(|| {
        // SAFETY: forwarded from this function's contract.
        let state = unsafe { engine_mut(engine)? };
        if workers == 0 {
            return Err(invalid("workers must be greater than 0"));
        }
        state.engine.spawn_decode_workers(workers as usize)?;
        Ok(())
    })
}

/// Registers an audio file as an asset and decodes it in the background. The
/// clip renders silence until the decode finishes. Watch for it with
/// `tpt_av_engine_poll_completed`. Needs `tpt_av_engine_spawn_decode_workers` first.
///
/// # Safety
///
/// `engine` must be a live handle used by the control thread, `path` a
/// NUL-terminated UTF-8 string, and `out_asset` writable.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_engine_queue_asset(
    engine: *mut TpAvEngine,
    path: *const c_char,
    out_asset: *mut u64,
) -> TpAvStatus {
    guard(|| {
        check_out(out_asset, "out_asset")?;
        // SAFETY: forwarded from this function's contract.
        let state = unsafe { engine_mut(engine)? };
        let path = unsafe { str_arg(path, "path")? };
        let id = state.engine.queue_asset(Path::new(path))?;
        // SAFETY: `out_asset` was checked for null.
        unsafe { out_asset.write(id.0) };
        Ok(())
    })
}

/// Writes up to `capacity` asset ids whose background decode has finished to
/// `out_ids`, and the number written to `out_count`. Ids that do not fit stay
/// queued for the next call, so none are lost. Call with `capacity` 0 to check
/// whether anything is pending, or loop until `out_count` is less than
/// `capacity`.
///
/// # Safety
///
/// `engine` must be a live handle used by the control thread. `out_ids` must
/// be writable for `capacity` values (it may be null when `capacity` is 0), and
/// `out_count` writable.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_engine_poll_completed(
    engine: *mut TpAvEngine,
    out_ids: *mut u64,
    capacity: usize,
    out_count: *mut usize,
) -> TpAvStatus {
    guard(|| {
        check_out(out_count, "out_count")?;
        // SAFETY: forwarded from this function's contract.
        let state = unsafe { engine_mut(engine)? };
        state
            .completed
            .extend(state.engine.completed_assets().into_iter().map(|id| id.0));
        let n = capacity.min(state.completed.len());
        if n > 0 {
            if out_ids.is_null() {
                return Err(null_arg("out_ids"));
            }
            // SAFETY: the caller guarantees `out_ids` holds `capacity` values, and `n <= capacity`.
            let out = unsafe { std::slice::from_raw_parts_mut(out_ids, n) };
            for (slot, id) in out.iter_mut().zip(state.completed.drain(..n)) {
                *slot = id;
            }
        }
        // SAFETY: `out_count` was checked for null.
        unsafe { out_count.write(n) };
        Ok(())
    })
}

/// Stops the decode workers, waiting for queued decodes to finish. Decoded
/// assets stay readable. Completion events not yet polled are discarded.
///
/// # Safety
///
/// `engine` must be a live handle used by the control thread.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_engine_finish_decode_workers(
    engine: *mut TpAvEngine,
) -> TpAvStatus {
    guard(|| {
        // SAFETY: forwarded from this function's contract.
        let state = unsafe { engine_mut(engine)? };
        state.engine.finish_decode_workers();
        Ok(())
    })
}

/// Builds (or reuses) a waveform overview of an asset in the engine, at
/// `buckets_per_second`. Writes the handle to `out`. Release it with
/// `tpt_av_overview_free`. The asset must already be decoded.
///
/// # Safety
///
/// `engine` must be a live handle used by the control thread, and `out` writable.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_engine_overview(
    engine: *mut TpAvEngine,
    asset: u64,
    buckets_per_second: u32,
    out: *mut *mut TpAvOverview,
) -> TpAvStatus {
    guard(|| {
        check_out(out, "out")?;
        // SAFETY: forwarded from this function's contract.
        let state = unsafe { engine_mut(engine)? };
        let bps = check_buckets_per_second(buckets_per_second)?;
        let overview = state.engine.overview(AssetId(asset), bps)?;
        // SAFETY: `out` was checked for null.
        unsafe { out.write(overview_handle(overview)) };
        Ok(())
    })
}
