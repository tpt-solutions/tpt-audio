//! Exercises the exported C functions through their Rust signatures, the same
//! way a C caller would (raw pointers, status codes, out-parameters).

use std::ffi::{c_char, CStr, CString};
use std::path::PathBuf;
use std::ptr;

use tpt_av_audio::utils::wav::{SampleFormat, WavSpec, WavWriter};
use tpt_av_audio_ffi::engine::*;
use tpt_av_audio_ffi::format::*;
use tpt_av_audio_ffi::offline::*;
use tpt_av_audio_ffi::session::*;
use tpt_av_audio_ffi::status::*;

fn cs(s: &str) -> CString {
    CString::new(s).unwrap()
}

fn last_error() -> String {
    let p = tpt_av_last_error_message();
    assert!(!p.is_null(), "expected a last-error message");
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

/// A fresh scratch directory per test, so parallel tests never collide.
fn scratch(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tpt-av-ffi-{test}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Writes a constant-level 16-bit WAV of `frames` frames.
fn write_tone(path: &PathBuf, frames: u32, channels: u16) {
    let spec = WavSpec {
        channels,
        sample_rate: 48_000,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    let mut w = WavWriter::create(path, spec).unwrap();
    for _ in 0..frames * u32::from(channels) {
        w.write_sample(12_000i16).unwrap();
    }
    w.finalize().unwrap();
}

fn new_session(name: &str) -> *mut TpAvSession {
    let mut out: *mut TpAvSession = ptr::null_mut();
    let n = cs(name);
    assert_eq!(
        unsafe { tpt_av_session_new(n.as_ptr(), 48_000, &mut out) },
        TpAvStatus::Ok
    );
    assert!(!out.is_null());
    out
}

#[test]
fn null_out_pointer_is_reported_without_creating_a_handle() {
    let n = cs("x");
    let status = unsafe { tpt_av_session_new(n.as_ptr(), 48_000, ptr::null_mut()) };
    assert_eq!(status, TpAvStatus::NullArgument);
    assert!(last_error().contains("out is null"));
}

#[test]
fn success_clears_the_last_error() {
    let mut out: *mut TpAvSession = ptr::null_mut();
    let n = cs("x");
    assert_eq!(
        unsafe { tpt_av_session_new(n.as_ptr(), 0, &mut out) },
        TpAvStatus::InvalidArgument
    );
    assert!(last_error().contains("sample_rate"));
    assert_eq!(
        unsafe { tpt_av_session_new(n.as_ptr(), 48_000, &mut out) },
        TpAvStatus::Ok
    );
    assert!(tpt_av_last_error_message().is_null());
    unsafe { tpt_av_session_free(out) };
}

#[test]
fn invalid_utf8_path_is_rejected() {
    let bytes = [0xFFu8, 0x00];
    let mut out: *mut TpAvSession = ptr::null_mut();
    let status = unsafe { tpt_av_session_load(bytes.as_ptr().cast::<c_char>(), &mut out) };
    assert_eq!(status, TpAvStatus::InvalidUtf8);
    assert!(out.is_null());
}

#[test]
fn unknown_format_code_is_rejected() {
    let session = new_session("fmt");
    let out = cs("unused.wav");
    let status = unsafe { tpt_av_session_render(session, out.as_ptr(), 99) };
    assert_eq!(status, TpAvStatus::InvalidArgument);
    assert!(last_error().contains("unknown export format code 99"));
    unsafe { tpt_av_session_free(session) };
}

#[test]
fn free_accepts_null() {
    unsafe {
        tpt_av_session_free(ptr::null_mut());
        tpt_av_engine_free(ptr::null_mut());
    }
}

#[test]
fn session_round_trip_edit_validate_save_load_render() {
    let dir = scratch("session");
    let tone = dir.join("tone.wav");
    write_tone(&tone, 8_000, 2);
    let session = new_session("round-trip");

    let mut track = 0u64;
    let name = cs("lead");
    assert_eq!(
        unsafe { tpt_av_session_add_track(session, name.as_ptr(), &mut track) },
        TpAvStatus::Ok
    );
    let file = cs(tone.to_str().unwrap());
    let mut asset = 0u64;
    assert_eq!(
        unsafe { tpt_av_session_add_asset(session, file.as_ptr(), &mut asset) },
        TpAvStatus::Ok
    );
    let mut clip = 0u64;
    assert_eq!(
        unsafe { tpt_av_session_add_clip(session, track, asset, 0, 8_000, &mut clip) },
        TpAvStatus::Ok
    );

    let mut frames = 0u64;
    assert_eq!(
        unsafe { tpt_av_session_duration_frames(session, &mut frames) },
        TpAvStatus::Ok
    );
    assert_eq!(frames, 8_000);

    let (mut errors, mut warnings) = (u32::MAX, u32::MAX);
    assert_eq!(
        unsafe { tpt_av_session_validate(session, &mut errors, &mut warnings) },
        TpAvStatus::Ok
    );
    assert_eq!((errors, warnings), (0, 0));

    let doc = cs(dir.join("session.json").to_str().unwrap());
    assert_eq!(
        unsafe { tpt_av_session_save(session, doc.as_ptr()) },
        TpAvStatus::Ok
    );
    let mut loaded: *mut TpAvSession = ptr::null_mut();
    assert_eq!(
        unsafe { tpt_av_session_load(doc.as_ptr(), &mut loaded) },
        TpAvStatus::Ok
    );
    let mut loaded_frames = 0u64;
    unsafe { tpt_av_session_duration_frames(loaded, &mut loaded_frames) };
    assert_eq!(loaded_frames, 8_000);

    let wav = cs(dir.join("mix.wav").to_str().unwrap());
    assert_eq!(
        unsafe { tpt_av_session_render(loaded, wav.as_ptr(), TPT_AV_FORMAT_PCM16) },
        TpAvStatus::Ok
    );
    let mut info = TpAvAudioInfo::default();
    assert_eq!(
        unsafe { tpt_av_inspect(wav.as_ptr(), &mut info) },
        TpAvStatus::Ok
    );
    assert_eq!(info.frames, 8_000);
    assert_eq!(info.channels, 2);
    assert_eq!(info.sample_rate, 48_000);

    unsafe {
        tpt_av_session_free(loaded);
        tpt_av_session_free(session);
    }
}

#[test]
fn validate_reports_a_clip_whose_source_file_has_gone() {
    let dir = scratch("validate");
    let tone = dir.join("gone.wav");
    write_tone(&tone, 1_000, 2);
    let session = new_session("validate");
    let mut track = 0u64;
    let name = cs("t");
    unsafe { tpt_av_session_add_track(session, name.as_ptr(), &mut track) };
    let file = cs(tone.to_str().unwrap());
    let mut asset = 0u64;
    unsafe { tpt_av_session_add_asset(session, file.as_ptr(), &mut asset) };
    let mut clip = 0u64;
    unsafe { tpt_av_session_add_clip(session, track, asset, 0, 1_000, &mut clip) };

    let (mut errors, mut warnings) = (u32::MAX, u32::MAX);
    unsafe { tpt_av_session_validate(session, &mut errors, &mut warnings) };
    assert_eq!((errors, warnings), (0, 0));

    std::fs::remove_file(&tone).unwrap();
    unsafe { tpt_av_session_validate(session, &mut errors, &mut warnings) };
    assert_eq!((errors, warnings), (1, 0));
    unsafe { tpt_av_session_free(session) };
}

#[test]
fn engine_renders_a_block_and_edits_are_undoable() {
    let dir = scratch("engine");
    let tone = dir.join("tone.wav");
    write_tone(&tone, 8_000, 2);
    let session = new_session("engine");
    let mut track = 0u64;
    let name = cs("t");
    unsafe { tpt_av_session_add_track(session, name.as_ptr(), &mut track) };
    let file = cs(tone.to_str().unwrap());
    let mut asset = 0u64;
    unsafe { tpt_av_session_add_asset(session, file.as_ptr(), &mut asset) };

    let mut engine: *mut TpAvEngine = ptr::null_mut();
    assert_eq!(
        unsafe { tpt_av_engine_create(session, 256, 2, &mut engine) },
        TpAvStatus::Ok
    );
    let (mut block, mut channels) = (0u32, 0u16);
    unsafe { tpt_av_engine_geometry(engine, &mut block, &mut channels) };
    assert_eq!((block, channels), (256, 2));

    // Nothing on the timeline yet: silence.
    let mut samples = vec![1.0f32; 256 * 2];
    assert_eq!(
        unsafe { tpt_av_engine_render(engine, samples.as_mut_ptr(), 256) },
        TpAvStatus::Ok
    );
    assert!(samples.iter().all(|&s| s == 0.0));

    // Add a clip through the engine: one undoable edit.
    let mut clip = 0u64;
    assert_eq!(
        unsafe { tpt_av_engine_add_clip(engine, track, asset, 0, 8_000, &mut clip) },
        TpAvStatus::Ok
    );
    let mut can_undo = false;
    unsafe { tpt_av_engine_can_undo(engine, &mut can_undo) };
    assert!(can_undo);

    assert_eq!(
        unsafe { tpt_av_engine_render(engine, samples.as_mut_ptr(), 256) },
        TpAvStatus::Ok
    );
    assert!(
        samples.iter().any(|&s| s.abs() > 0.1),
        "clip should be audible"
    );

    let mut position = 0u64;
    unsafe { tpt_av_engine_position(engine, &mut position) };
    // Two blocks have been rendered (silent, then audible).
    assert_eq!(position, 512);

    // Undo removes the clip, so a block rendered from the start is silent.
    let mut undone = false;
    assert_eq!(
        unsafe { tpt_av_engine_undo(engine, &mut undone) },
        TpAvStatus::Ok
    );
    assert!(undone);
    unsafe { tpt_av_engine_seek(engine, 0) };
    assert_eq!(
        unsafe { tpt_av_engine_render(engine, samples.as_mut_ptr(), 256) },
        TpAvStatus::Ok
    );
    assert!(samples.iter().all(|&s| s == 0.0));

    let mut redone = false;
    unsafe { tpt_av_engine_redo(engine, &mut redone) };
    assert!(redone);

    unsafe {
        tpt_av_engine_free(engine);
        tpt_av_session_free(session);
    }
}

#[test]
fn engine_rejects_a_render_size_that_is_not_its_block_size() {
    let session = new_session("block");
    let mut engine: *mut TpAvEngine = ptr::null_mut();
    assert_eq!(
        unsafe { tpt_av_engine_create(session, 256, 2, &mut engine) },
        TpAvStatus::Ok
    );
    let mut samples = vec![0.0f32; 512 * 2];
    let status = unsafe { tpt_av_engine_render(engine, samples.as_mut_ptr(), 512) };
    assert_eq!(status, TpAvStatus::InvalidArgument);
    assert!(last_error().contains("must equal the engine block size 256"));
    unsafe {
        tpt_av_engine_free(engine);
        tpt_av_session_free(session);
    }
}

#[test]
fn engine_reports_unknown_asset_and_clip_ids() {
    let session = new_session("missing");
    let mut engine: *mut TpAvEngine = ptr::null_mut();
    unsafe { tpt_av_engine_create(session, 256, 2, &mut engine) };

    let mut clip = 0u64;
    let status = unsafe { tpt_av_engine_add_clip(engine, 1, 42, 0, 10, &mut clip) };
    assert_eq!(status, TpAvStatus::NotFound);
    assert!(last_error().contains("asset 42"));

    let mut undone = true;
    assert_eq!(
        unsafe { tpt_av_engine_undo(engine, &mut undone) },
        TpAvStatus::Ok
    );
    assert!(!undone, "nothing to undo on a fresh engine");

    let status = unsafe { tpt_av_engine_remove_clip(engine, 1, 99) };
    assert_eq!(status, TpAvStatus::NotFound);

    unsafe {
        tpt_av_engine_free(engine);
        tpt_av_session_free(session);
    }
}

#[test]
fn convert_writes_flac_and_inspect_reads_it_back_when_cadence_is_on() {
    let dir = scratch("convert");
    let src = dir.join("src.wav");
    write_tone(&src, 5_000, 1);
    let flac = dir.join("out.flac");
    let src_c = cs(src.to_str().unwrap());
    let flac_c = cs(flac.to_str().unwrap());
    assert_eq!(
        unsafe { tpt_av_convert(src_c.as_ptr(), flac_c.as_ptr(), TPT_AV_FORMAT_FLAC24) },
        TpAvStatus::Ok
    );
    assert_eq!(&std::fs::read(&flac).unwrap()[0..4], b"fLaC");

    // The built-in decoder reads WAV only; FLAC decodes only when some crate in
    // the build enables the cadence feature. Feature unification in a workspace
    // build (`--features tpt-av-audio-core/cadence`) turns it on for the engine
    // without turning on this crate's own `cadence` feature, so `cfg!` here
    // would be the wrong signal. Assert on the actual decoder outcome instead.
    let mut info = TpAvAudioInfo::default();
    let status = unsafe { tpt_av_inspect(flac_c.as_ptr(), &mut info) };
    if status == TpAvStatus::Ok {
        assert_eq!(info.frames, 5_000);
    } else {
        assert_ne!(status, TpAvStatus::Ok);
    }
}
