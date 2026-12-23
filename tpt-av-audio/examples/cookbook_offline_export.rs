//! Cookbook: render a two-track, faded session to a 32-bit float WAV.
//!
//! Uses a synthetic asset, so no input files and no audio device are needed.
//!
//! ```text
//! cargo run -p tpt-av-audio --example cookbook_offline_export -- out.wav
//! ```

use std::f32::consts::PI;
use std::sync::Arc;

use tpt_av_audio::core_engine::{AssetPcm, AssetStore};
use tpt_av_audio::offline::render_with_store_opts;
use tpt_av_audio::timeline::{AssetId, AudioAsset, Clip, Session};
use tpt_av_audio::WavExportFormat;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let output = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "cookbook_export.wav".to_string());
    const RATE: u32 = 48_000;

    // Three seconds of a 220 Hz tone, stereo with the right channel at half level.
    let frames = 3 * RATE as usize;
    let mut data = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let t = i as f32 / RATE as f32;
        let v = (2.0 * PI * 220.0 * t).sin() * 0.3;
        data.push(v);
        data.push(v * 0.5);
    }

    // Register the asset on the session (it assigns the id), then store its PCM
    // under that id.
    let mut session = Session::new("cookbook export", RATE);
    let asset = session.register_asset(AudioAsset {
        id: AssetId(0),
        file_path: "synth://tone".into(),
        duration_frames: frames as u64,
        sample_rate: RATE,
        channels: 2,
    });
    let store = Arc::new(AssetStore::new());
    store.insert(
        asset,
        AssetPcm {
            sample_rate: RATE,
            channels: 2,
            data,
        },
    );

    // Two tracks. The body clip starts before the intro ends, so the two
    // overlap and their fades crossfade the join.
    let intro = session.add_track("intro");
    let body = session.add_track("body");
    let c1 = session.generate_clip_id();
    let c2 = session.generate_clip_id();
    session
        .track_mut(intro)
        .unwrap()
        .insert_clip(Clip::new(c1, asset, 0, 96_000).with_fades(4_800, 9_600));
    session
        .track_mut(body)
        .unwrap()
        .insert_clip(Clip::new(c2, asset, 72_000, 96_000).with_fades(9_600, 4_800));

    render_with_store_opts(&session, store, &output, WavExportFormat::Float32)?;
    println!(
        "wrote {output}: {:.2} s, 2 channels, 32-bit float",
        session.duration_frames() as f64 / f64::from(RATE)
    );
    Ok(())
}
