//! Smoke tests for the real OS backend on the current host.
//!
//! These exercise the platform code (WASAPI, PipeWire, CoreAudio) rather
//! than the null backend, so they only make sense on a machine with the
//! audio stack available. They are opt-in: set `TPT_AUDIO_OS_TESTS=1`.
//! CI sets it on macOS and on the Linux job, which starts a PipeWire daemon
//! with a null sink first.
//!
//! - `TPT_AUDIO_EXPECT_DEVICE=1` turns "no output device" into a failure.
//!   Set it only where a device is guaranteed (the Linux null sink).
//! - Without it, a host with no output device passes with a logged skip.

use std::time::{Duration, Instant};

use tpt_av_audio_io::backend::default_backend;
use tpt_av_audio_io::{Direction, StreamConfig};
use tpt_av_audio_utils::AudioBuffer;

fn enabled() -> bool {
    std::env::var("TPT_AUDIO_OS_TESTS").as_deref() == Ok("1")
}

fn expect_device() -> bool {
    std::env::var("TPT_AUDIO_EXPECT_DEVICE").as_deref() == Ok("1")
}

#[test]
fn enumeration_succeeds_and_lists_outputs_when_expected() {
    if !enabled() {
        return;
    }
    let backend = default_backend().expect("default backend for this platform");
    let devices = backend
        .enumerate_devices()
        .expect("device enumeration must not fail");

    eprintln!("{}: {} device(s)", backend.name(), devices.len());
    for d in &devices {
        eprintln!("  {:?} {:?} ({})", d.direction, d.name, d.id.0);
    }

    if expect_device() {
        assert!(
            devices.iter().any(|d| d.direction == Direction::Output),
            "TPT_AUDIO_EXPECT_DEVICE is set but no output device was listed"
        );
    }
}

#[test]
fn playback_accepts_silence_without_stalling() {
    if !enabled() {
        return;
    }
    let backend = default_backend().expect("default backend for this platform");
    let devices = backend.enumerate_devices().expect("enumerate");

    let device = devices
        .iter()
        .find(|d| d.direction == Direction::Output && d.is_default)
        .or_else(|| devices.iter().find(|d| d.direction == Direction::Output));
    let Some(device) = device else {
        assert!(
            !expect_device(),
            "TPT_AUDIO_EXPECT_DEVICE is set but there is no output device to play to"
        );
        eprintln!("no output device on this host; skipping playback");
        return;
    };

    let config = StreamConfig::default_output();
    let mut writer = backend
        .open_output_writer(device, config)
        .unwrap_or_else(|e| panic!("open output on '{}': {e}", device.name));

    // About a quarter second of silence. The writer blocks when the device
    // is full, so the overall time bound catches a stalled device.
    let buffer = AudioBuffer::new(config.buffer_size, config.channels);
    let blocks = config.sample_rate as usize / config.buffer_size / 4;
    let start = Instant::now();
    for _ in 0..blocks {
        writer.write(&buffer).expect("write silence");
    }
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_secs(10),
        "writing {blocks} blocks took {elapsed:?}; the device appears stalled"
    );
}
