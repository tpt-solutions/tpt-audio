//! Cookbook: build a waveform overview for drawing a clip in a UI.
//!
//! The overview stores min/max peaks per bucket, so any zoom level can be
//! drawn without rescanning the samples. This example prints a text version
//! of the waveform for a quiet-then-loud signal.
//!
//! ```text
//! cargo run -p tpt-av-audio --example cookbook_waveform_overview
//! ```

use std::f32::consts::PI;

use tpt_av_audio::core_engine::{AssetPcm, WaveformOverview};

const RATE: u32 = 48_000;

fn bar(level: f32) -> char {
    // Map 0.0..=1.0 to a density ramp so louder sections look darker.
    const RAMP: [char; 5] = [' ', '.', ':', '+', '#'];
    let idx = (level.clamp(0.0, 1.0) * (RAMP.len() - 1) as f32).round() as usize;
    RAMP[idx]
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Two seconds of mono tone: quiet for the first second, loud for the second.
    let frames = 2 * RATE as usize;
    let data: Vec<f32> = (0..frames)
        .map(|i| {
            let amp = if i < RATE as usize { 0.1 } else { 0.8 };
            (2.0 * PI * 330.0 * i as f32 / RATE as f32).sin() * amp
        })
        .collect();
    let pcm = AssetPcm {
        sample_rate: RATE,
        channels: 1,
        data,
    };

    // 50 buckets per second: about 20 ms of audio per column.
    let overview = WaveformOverview::from_pcm(&pcm, 50);
    println!(
        "{} buckets over {:.1} s",
        overview.bucket_count(),
        overview.duration_seconds()
    );

    // Draw the full clip in 60 columns, using the window helper for each column.
    let columns = 60;
    let mut line = String::new();
    for col in 0..columns {
        let start = frames as u64 * col as u64 / columns as u64;
        let end = frames as u64 * (col as u64 + 1) / columns as u64;
        let (min, max) = overview.min_max_window(start, end);
        line.push(bar(min.abs().max(max.abs())));
    }
    println!("[{line}]");
    println!("left half is 0.1 amplitude, right half is 0.8");
    Ok(())
}
