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

/// Plays a 440 Hz tone to the CI null sink and records the sink's monitor with
/// `pw-cat`. The check then confirms the tone arrived at the expected pitch and
/// level. This covers the whole Linux playback path: the backend writer,
/// `pw-cat`, and PipeWire routing. The silence test above cannot catch a sink
/// that drops audio.
#[cfg(target_os = "linux")]
#[test]
fn tone_played_to_null_sink_is_recorded_from_its_monitor() {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::sync::{Arc, Mutex};

    if !enabled() {
        return;
    }
    const TONE_HZ: f32 = 440.0;
    const TONE_LEVEL: f32 = 0.5;
    const PLAY_SECONDS: f32 = 0.75;

    let backend = default_backend().expect("default backend for this platform");
    let devices = backend.enumerate_devices().expect("enumerate");
    let outputs: Vec<(String, String)> = devices
        .iter()
        .filter(|d| d.direction == Direction::Output)
        .map(|d| (d.name.clone(), d.id.0.clone()))
        .collect();
    let sink = devices
        .iter()
        .find(|d| d.direction == Direction::Output && d.name.contains("ci-null"))
        .unwrap_or_else(|| panic!("CI null sink not found; output devices: {outputs:?}"));
    eprintln!("playing to '{}' (node {})", sink.name, sink.id.0);

    // Record the sink's monitor. `stream.capture.sink` makes pw-cat capture what
    // the sink plays, not a microphone.
    let mut probe = Command::new("pw-cat")
        .args([
            "--record",
            "--raw",
            "--format=f32",
            "--rate",
            "48000",
            "--channels",
            "2",
            "--target",
            &sink.id.0,
            "--properties={ stream.capture.sink=true }",
            "-",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn pw-cat record");
    let mut probe_out = probe.stdout.take().expect("probe stdout");
    let captured = Arc::new(Mutex::new(Vec::<u8>::new()));
    let sink_buf = Arc::clone(&captured);
    let reader = std::thread::spawn(move || {
        let mut chunk = [0u8; 4096];
        loop {
            match probe_out.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => sink_buf
                    .lock()
                    .expect("capture buffer")
                    .extend_from_slice(&chunk[..n]),
            }
        }
    });
    // Give the recorder time to link to the monitor before playback starts.
    std::thread::sleep(Duration::from_millis(500));

    let config = StreamConfig::default_output();
    let mut writer = backend
        .open_output_writer(sink, config)
        .unwrap_or_else(|e| panic!("open output on '{}': {e}", sink.name));
    let total_frames = (PLAY_SECONDS * config.sample_rate as f32) as usize;
    let step = std::f32::consts::TAU * TONE_HZ / config.sample_rate as f32;
    let mut phase = 0.0f32;
    let mut written = 0;
    while written < total_frames {
        let mut block = AudioBuffer::new(config.buffer_size, config.channels);
        for frame in 0..config.buffer_size {
            let sample = TONE_LEVEL * phase.sin();
            phase = (phase + step) % std::f32::consts::TAU;
            for ch in 0..config.channels as usize {
                block.data[frame * config.channels as usize + ch] = sample;
            }
        }
        writer.write(&block).expect("write tone");
        written += config.buffer_size;
    }
    drop(writer);

    // Let the tail reach the monitor, then stop the recorder.
    std::thread::sleep(Duration::from_millis(500));
    let _ = probe.kill();
    let _ = probe.wait();
    reader.join().expect("capture reader thread");
    let mut probe_err = String::new();
    if let Some(mut err) = probe.stderr.take() {
        let _ = err.read_to_string(&mut probe_err);
    }

    let bytes = captured.lock().expect("capture buffer").clone();
    let samples: Vec<f32> = bytes
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect();
    // Interleaved stereo; the left channel carries the tone.
    let left: Vec<f32> = samples.iter().step_by(2).copied().collect();
    let loud: Vec<usize> = (0..left.len()).filter(|&i| left[i].abs() > 0.1).collect();
    let min_loud = (config.sample_rate as f32 * PLAY_SECONDS / 3.0) as usize;
    assert!(
        loud.len() >= min_loud,
        "tone not recorded from the monitor: {} loud frames of {} captured (need {min_loud}); pw-cat stderr: {probe_err}",
        loud.len(),
        left.len()
    );

    let peak = left.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    assert!(
        peak > TONE_LEVEL * 0.6,
        "recorded peak {peak} is too low for a {TONE_LEVEL} tone"
    );

    // Pitch from zero crossings across the span that carries the tone.
    let first = loud[0];
    let last = *loud.last().expect("non-empty loud set");
    let crossings = (first + 1..=last)
        .filter(|&i| (left[i - 1] < 0.0) != (left[i] < 0.0))
        .count();
    let seconds = (last - first) as f32 / config.sample_rate as f32;
    let freq = crossings as f32 / 2.0 / seconds;
    eprintln!(
        "recorded {:.3}s of tone at {freq:.1} Hz, peak {peak:.3}",
        seconds
    );
    assert!(
        (freq - TONE_HZ).abs() < 10.0,
        "recorded tone is {freq:.1} Hz, expected {TONE_HZ} Hz"
    );
}
