//! Tests for the overview, decode-worker, and plugin parts of the C surface,
//! called through their Rust signatures the way a C caller would call them.
//!
//! The plugin tests load a real `.clap` bundle when `TPT_CLAP_GAIN_FIXTURE`
//! points at the built `clap-gain` fixture (see `tpt-av-audio-plugin/tests`).
//! Without the variable they are skipped, so a plain `cargo test` still passes.

use std::ffi::{c_char, CStr, CString};
use std::path::PathBuf;
use std::ptr;
use std::time::{Duration, Instant};

use tpt_av_audio::utils::wav::{SampleFormat, WavSpec, WavWriter};
use tpt_av_audio_ffi::engine::*;
use tpt_av_audio_ffi::overview::*;
use tpt_av_audio_ffi::plugin::*;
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

fn scratch(test: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("tpt-av-ffi-surface-{test}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Writes a constant-level 16-bit stereo 48 kHz WAV of `frames` frames.
fn write_tone(path: &PathBuf, frames: u32) {
    let spec = WavSpec {
        channels: 2,
        sample_rate: 48_000,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    let mut w = WavWriter::create(path, spec).unwrap();
    for _ in 0..frames * 2 {
        w.write_sample(12_000i16).unwrap();
    }
    w.finalize().unwrap();
}

fn new_session() -> *mut TpAvSession {
    let mut out: *mut TpAvSession = ptr::null_mut();
    let n = cs("surface");
    assert_eq!(
        unsafe { tpt_av_session_new(n.as_ptr(), 48_000, &mut out) },
        TpAvStatus::Ok
    );
    out
}

fn new_engine() -> *mut TpAvEngine {
    let session = new_session();
    let mut engine: *mut TpAvEngine = ptr::null_mut();
    assert_eq!(
        unsafe { tpt_av_engine_create(session, 256, 2, &mut engine) },
        TpAvStatus::Ok
    );
    unsafe { tpt_av_session_free(session) };
    engine
}

fn overview_info(ov: *const TpAvOverview) -> TpAvOverviewInfo {
    let mut info = TpAvOverviewInfo::default();
    assert_eq!(
        unsafe { tpt_av_overview_info(ov, &mut info) },
        TpAvStatus::Ok
    );
    info
}

// ---- Waveform overviews ----------------------------------------------------

#[test]
fn overview_from_file_reports_shape_and_peaks() {
    let path = scratch("overview").join("tone.wav");
    write_tone(&path, 4_800); // 0.1 s at 48 kHz
    let p = cs(path.to_str().unwrap());

    let mut ov: *mut TpAvOverview = ptr::null_mut();
    assert_eq!(
        unsafe { tpt_av_overview_from_file(p.as_ptr(), 100, &mut ov) },
        TpAvStatus::Ok
    );
    let info = overview_info(ov);
    assert_eq!(info.buckets_per_second, 100);
    assert_eq!(info.sample_rate, 48_000);
    assert_eq!(info.channels, 2);
    assert_eq!(info.bucket_count, 10);
    assert!((info.duration_seconds - 0.1).abs() < 1e-9);

    // A constant 12000/32768 tone: every bucket is flat at about 0.366.
    let (mut min, mut max) = (0.0f32, 0.0f32);
    assert_eq!(
        unsafe { tpt_av_overview_min_max(ov, 3, &mut min, &mut max) },
        TpAvStatus::Ok
    );
    let expected = 12_000.0 / 32_768.0;
    assert!((min - expected).abs() < 1e-3, "min {min}");
    assert!((max - expected).abs() < 1e-3, "max {max}");

    // A window over the whole asset matches the same flat peak.
    let (mut wmin, mut wmax) = (0.0f32, 0.0f32);
    assert_eq!(
        unsafe { tpt_av_overview_min_max_window(ov, 0, 4_800, &mut wmin, &mut wmax) },
        TpAvStatus::Ok
    );
    assert!((wmax - expected).abs() < 1e-3 && (wmin - expected).abs() < 1e-3);

    unsafe { tpt_av_overview_free(ov) };
}

#[test]
fn overview_refuses_bad_arguments_with_a_message() {
    let path = scratch("overview-args").join("tone.wav");
    write_tone(&path, 4_800);
    let p = cs(path.to_str().unwrap());
    let mut ov: *mut TpAvOverview = ptr::null_mut();
    assert_eq!(
        unsafe { tpt_av_overview_from_file(p.as_ptr(), 100, &mut ov) },
        TpAvStatus::Ok
    );
    let (mut min, mut max) = (0.0f32, 0.0f32);

    // Zero bucket rate is refused before any decoding happens.
    let mut zero: *mut TpAvOverview = ptr::null_mut();
    assert_eq!(
        unsafe { tpt_av_overview_from_file(p.as_ptr(), 0, &mut zero) },
        TpAvStatus::InvalidArgument
    );
    assert!(zero.is_null());

    // Bucket indices must be in range; the count is 10, so 10 is out.
    assert_eq!(
        unsafe { tpt_av_overview_min_max(ov, 10, &mut min, &mut max) },
        TpAvStatus::InvalidArgument
    );
    assert!(last_error().contains("out of range"));

    // A window that ends before it starts is refused.
    assert_eq!(
        unsafe { tpt_av_overview_min_max_window(ov, 100, 50, &mut min, &mut max) },
        TpAvStatus::InvalidArgument
    );

    // Null outputs and a null handle are reported, not dereferenced.
    assert_eq!(
        unsafe { tpt_av_overview_min_max(ov, 0, ptr::null_mut(), &mut max) },
        TpAvStatus::NullArgument
    );
    assert_eq!(
        unsafe { tpt_av_overview_min_max(ptr::null(), 0, &mut min, &mut max) },
        TpAvStatus::NullArgument
    );

    unsafe { tpt_av_overview_free(ov) };
    unsafe { tpt_av_overview_free(ptr::null_mut()) }; // null is a no-op
}

#[test]
fn overview_from_missing_file_writes_no_handle() {
    let p = cs("/definitely/not/a/real/file.wav");
    let mut ov: *mut TpAvOverview = ptr::null_mut();
    let status = unsafe { tpt_av_overview_from_file(p.as_ptr(), 100, &mut ov) };
    assert_ne!(status, TpAvStatus::Ok);
    assert!(ov.is_null());
    assert!(!last_error().is_empty());
}

#[test]
fn engine_overview_matches_a_decoded_asset() {
    let path = scratch("engine-overview").join("tone.wav");
    write_tone(&path, 9_600); // 0.2 s
    let engine = new_engine();
    let p = cs(path.to_str().unwrap());

    let mut asset = 0u64;
    assert_eq!(
        unsafe { tpt_av_engine_load_asset(engine, p.as_ptr(), &mut asset) },
        TpAvStatus::Ok
    );

    let mut ov: *mut TpAvOverview = ptr::null_mut();
    assert_eq!(
        unsafe { tpt_av_engine_overview(engine, asset, 50, &mut ov) },
        TpAvStatus::Ok
    );
    let info = overview_info(ov);
    assert_eq!(info.bucket_count, 10); // 0.2 s at 50 buckets per second
    assert_eq!(info.buckets_per_second, 50);

    // An asset the engine does not know is NotFound.
    let mut missing: *mut TpAvOverview = ptr::null_mut();
    assert_eq!(
        unsafe { tpt_av_engine_overview(engine, 999, 50, &mut missing) },
        TpAvStatus::NotFound
    );
    assert!(missing.is_null());

    unsafe { tpt_av_overview_free(ov) };
    unsafe { tpt_av_engine_free(engine) };
}

// ---- Background decode workers ---------------------------------------------

#[test]
fn queued_assets_decode_in_the_background_and_no_completion_is_lost() {
    let dir = scratch("decode-workers");
    let a = dir.join("a.wav");
    let b = dir.join("b.wav");
    write_tone(&a, 480);
    write_tone(&b, 960);
    let engine = new_engine();
    let pa = cs(a.to_str().unwrap());
    let pb = cs(b.to_str().unwrap());
    let mut asset = 0u64;

    // Queueing needs workers first.
    assert_eq!(
        unsafe { tpt_av_engine_queue_asset(engine, pa.as_ptr(), &mut asset) },
        TpAvStatus::InvalidConfig
    );
    assert_eq!(
        unsafe { tpt_av_engine_spawn_decode_workers(engine, 0) },
        TpAvStatus::InvalidArgument
    );
    assert_eq!(
        unsafe { tpt_av_engine_spawn_decode_workers(engine, 2) },
        TpAvStatus::Ok
    );

    let mut id_a = 0u64;
    let mut id_b = 0u64;
    assert_eq!(
        unsafe { tpt_av_engine_queue_asset(engine, pa.as_ptr(), &mut id_a) },
        TpAvStatus::Ok
    );
    assert_eq!(
        unsafe { tpt_av_engine_queue_asset(engine, pb.as_ptr(), &mut id_b) },
        TpAvStatus::Ok
    );

    // Drain one id at a time, so both completions must survive the small buffer.
    let mut seen: Vec<u64> = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    while seen.len() < 2 && Instant::now() < deadline {
        let mut slot = 0u64;
        let mut count = 0usize;
        assert_eq!(
            unsafe { tpt_av_engine_poll_completed(engine, &mut slot, 1, &mut count) },
            TpAvStatus::Ok
        );
        if count == 1 {
            seen.push(slot);
        } else {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    seen.sort_unstable();
    let mut expected = vec![id_a, id_b];
    expected.sort_unstable();
    assert_eq!(seen, expected);

    // Nothing left: a zero-capacity poll reports zero written.
    let mut count = 99usize;
    assert_eq!(
        unsafe { tpt_av_engine_poll_completed(engine, ptr::null_mut(), 0, &mut count) },
        TpAvStatus::Ok
    );
    assert_eq!(count, 0);

    // With nothing pending, even a non-zero capacity writes nothing, so a null buffer is fine.
    assert_eq!(
        unsafe { tpt_av_engine_poll_completed(engine, ptr::null_mut(), 4, &mut count) },
        TpAvStatus::Ok
    );
    assert_eq!(count, 0);

    // The decoded asset is usable straight away.
    let mut ov: *mut TpAvOverview = ptr::null_mut();
    assert_eq!(
        unsafe { tpt_av_engine_overview(engine, id_b, 100, &mut ov) },
        TpAvStatus::Ok
    );
    assert_eq!(overview_info(ov).bucket_count, 2); // 960 frames = 0.02 s
    unsafe { tpt_av_overview_free(ov) };

    assert_eq!(
        unsafe { tpt_av_engine_finish_decode_workers(engine) },
        TpAvStatus::Ok
    );
    unsafe { tpt_av_engine_free(engine) };
}

// ---- Plugins ---------------------------------------------------------------

#[test]
fn scan_lists_bundles_and_checks_indices() {
    let mut list: *mut TpAvPluginList = ptr::null_mut();
    assert_eq!(unsafe { tpt_av_plugin_scan(&mut list) }, TpAvStatus::Ok);
    assert!(!list.is_null());

    let mut len = usize::MAX;
    assert_eq!(
        unsafe { tpt_av_plugin_list_len(list, &mut len) },
        TpAvStatus::Ok
    );
    if len > 0 {
        let mut path: *const c_char = ptr::null();
        assert_eq!(
            unsafe { tpt_av_plugin_list_path(list, 0, &mut path) },
            TpAvStatus::Ok
        );
        assert!(!path.is_null());
    }
    let mut path: *const c_char = ptr::null();
    assert_eq!(
        unsafe { tpt_av_plugin_list_path(list, len, &mut path) },
        TpAvStatus::InvalidArgument
    );
    unsafe { tpt_av_plugin_list_free(list) };
}

#[test]
fn loading_refuses_bad_arguments_and_missing_bundles() {
    let p = cs("/definitely/not/a/plugin.clap");
    let mut plugin: *mut TpAvPlugin = ptr::null_mut();

    assert_eq!(
        unsafe { tpt_av_plugin_load(p.as_ptr(), 0.0, 2, 512, &mut plugin) },
        TpAvStatus::InvalidArgument
    );
    assert_eq!(
        unsafe { tpt_av_plugin_load(p.as_ptr(), 48_000.0, 0, 512, &mut plugin) },
        TpAvStatus::InvalidArgument
    );
    assert_eq!(
        unsafe { tpt_av_plugin_load(p.as_ptr(), 48_000.0, 2, 0, &mut plugin) },
        TpAvStatus::InvalidArgument
    );
    assert!(plugin.is_null());

    let status = unsafe { tpt_av_plugin_load(p.as_ptr(), 48_000.0, 2, 512, &mut plugin) };
    assert_ne!(status, TpAvStatus::Ok);
    assert!(plugin.is_null());
    assert!(!last_error().is_empty());
}

/// Loads the clap-gain fixture, or returns `None` (skipping) when it is not configured.
fn load_fixture() -> Option<*mut TpAvPlugin> {
    let path = std::env::var("TPT_CLAP_GAIN_FIXTURE").ok()?;
    let p = cs(&path);
    let mut plugin: *mut TpAvPlugin = ptr::null_mut();
    assert_eq!(
        unsafe { tpt_av_plugin_load(p.as_ptr(), 48_000.0, 2, 512, &mut plugin) },
        TpAvStatus::Ok,
        "load {path}: {}",
        last_error()
    );
    Some(plugin)
}

fn stereo_block(frames: usize, level: f32) -> Vec<f32> {
    vec![level; frames * 2]
}

#[test]
fn fixture_plugin_exposes_its_parameters_and_name() {
    let Some(plugin) = load_fixture() else {
        eprintln!("skipped: set TPT_CLAP_GAIN_FIXTURE to the built clap-gain bundle");
        return;
    };

    let mut name: *const c_char = ptr::null();
    assert_eq!(
        unsafe { tpt_av_plugin_name(plugin, &mut name) },
        TpAvStatus::Ok
    );
    assert_eq!(
        unsafe { CStr::from_ptr(name) }.to_str().unwrap(),
        "TPT Test Gain"
    );

    let mut count = 0usize;
    assert_eq!(
        unsafe { tpt_av_plugin_parameter_count(plugin, &mut count) },
        TpAvStatus::Ok
    );
    assert_eq!(count, 1);

    let mut info = TpAvParameterInfo {
        id: u32::MAX,
        default_value: 0.0,
        min: 0.0,
        max: 0.0,
        name: ptr::null(),
    };
    assert_eq!(
        unsafe { tpt_av_plugin_parameter_info(plugin, 0, &mut info) },
        TpAvStatus::Ok
    );
    assert_eq!(info.id, 0);
    assert!((info.default_value - 0.5).abs() < 1e-6);
    assert_eq!(
        unsafe { CStr::from_ptr(info.name) }.to_str().unwrap(),
        "Gain"
    );
    assert_eq!(
        unsafe { tpt_av_plugin_parameter_info(plugin, 1, &mut info) },
        TpAvStatus::InvalidArgument
    );

    unsafe { tpt_av_plugin_free(plugin) };
}

#[test]
fn fixture_parameter_and_processing_round_trip() {
    let Some(plugin) = load_fixture() else {
        eprintln!("skipped: set TPT_CLAP_GAIN_FIXTURE to the built clap-gain bundle");
        return;
    };

    // The default gain is 0.5, so a 0.8 block comes out at 0.4.
    let mut block = stereo_block(256, 0.8);
    assert_eq!(
        unsafe { tpt_av_plugin_process(plugin, block.as_mut_ptr(), 256) },
        TpAvStatus::Ok
    );
    assert!(block.iter().all(|s| (s - 0.4).abs() < 1e-6));

    // Unknown ids are NotFound, and non-finite values are refused.
    assert_eq!(
        unsafe { tpt_av_plugin_set_parameter(plugin, 99, 0.5) },
        TpAvStatus::NotFound
    );
    assert_eq!(
        unsafe { tpt_av_plugin_set_parameter(plugin, 0, f32::NAN) },
        TpAvStatus::InvalidArgument
    );

    // Set gain to 1.0: the same block now passes through unchanged.
    assert_eq!(
        unsafe { tpt_av_plugin_set_parameter(plugin, 0, 1.0) },
        TpAvStatus::Ok
    );
    let mut block = stereo_block(256, 0.8);
    assert_eq!(
        unsafe { tpt_av_plugin_process(plugin, block.as_mut_ptr(), 256) },
        TpAvStatus::Ok
    );
    assert!(block.iter().all(|s| (s - 0.8).abs() < 1e-6));

    unsafe { tpt_av_plugin_free(plugin) };
}

#[test]
fn fixture_parameter_change_lands_at_its_frame_offset() {
    let Some(plugin) = load_fixture() else {
        eprintln!("skipped: set TPT_CLAP_GAIN_FIXTURE to the built clap-gain bundle");
        return;
    };

    // Raise gain to 1.0 at frame 256 of a 512-frame block.
    assert_eq!(
        unsafe { tpt_av_plugin_set_parameter_at(plugin, 0, 1.0, 256) },
        TpAvStatus::Ok
    );
    // An offset past the largest block is refused.
    assert_eq!(
        unsafe { tpt_av_plugin_set_parameter_at(plugin, 0, 1.0, 512) },
        TpAvStatus::InvalidArgument
    );

    let mut block = stereo_block(512, 0.8);
    assert_eq!(
        unsafe { tpt_av_plugin_process(plugin, block.as_mut_ptr(), 512) },
        TpAvStatus::Ok
    );
    assert!(block[..256 * 2].iter().all(|s| (s - 0.4).abs() < 1e-6));
    assert!(block[256 * 2..].iter().all(|s| (s - 0.8).abs() < 1e-6));

    unsafe { tpt_av_plugin_free(plugin) };
}

#[test]
fn fixture_note_on_reaches_the_plugin() {
    let Some(plugin) = load_fixture() else {
        eprintln!("skipped: set TPT_CLAP_GAIN_FIXTURE to the built clap-gain bundle");
        return;
    };

    // The fixture sets its gain to the note velocity, so 0.25 gives 0.8 * 0.25.
    assert_eq!(
        unsafe { tpt_av_plugin_note_on(plugin, 0, 60, 0.25) },
        TpAvStatus::Ok
    );
    let mut block = stereo_block(256, 0.8);
    assert_eq!(
        unsafe { tpt_av_plugin_process(plugin, block.as_mut_ptr(), 256) },
        TpAvStatus::Ok
    );
    assert!(block.iter().all(|s| (s - 0.2).abs() < 1e-6));

    let mut dropped = usize::MAX;
    assert_eq!(
        unsafe { tpt_av_plugin_dropped_events(plugin, &mut dropped) },
        TpAvStatus::Ok
    );
    assert_eq!(dropped, 0);

    unsafe { tpt_av_plugin_free(plugin) };
}

#[test]
fn process_refuses_oversized_and_null_blocks() {
    let Some(plugin) = load_fixture() else {
        eprintln!("skipped: set TPT_CLAP_GAIN_FIXTURE to the built clap-gain bundle");
        return;
    };

    let mut block = stereo_block(513, 0.8);
    assert_eq!(
        unsafe { tpt_av_plugin_process(plugin, block.as_mut_ptr(), 513) },
        TpAvStatus::InvalidArgument
    );
    assert_eq!(
        unsafe { tpt_av_plugin_process(plugin, ptr::null_mut(), 256) },
        TpAvStatus::NullArgument
    );
    // Zero frames is a valid no-op, even with a null buffer.
    assert_eq!(
        unsafe { tpt_av_plugin_process(plugin, ptr::null_mut(), 0) },
        TpAvStatus::Ok
    );

    unsafe { tpt_av_plugin_free(plugin) };
}
