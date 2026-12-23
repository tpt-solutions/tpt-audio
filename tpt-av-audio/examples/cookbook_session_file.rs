//! Cookbook: write a session file that the `tpt-av` CLI can validate and render.
//!
//! Builds a one-clip session around an existing WAV file and saves it as JSON.
//!
//! ```text
//! cargo run -p tpt-av-audio --example cookbook_session_file -- \
//!     tpt-av-audio-core/examples/podcast_demo_assets/voice.wav demo_session.json
//! cargo run -p tpt-av-audio --bin tpt-av -- validate demo_session.json
//! cargo run -p tpt-av-audio --bin tpt-av -- render demo_session.json demo.wav
//! ```

use std::error::Error;
use std::path::Path;

use tpt_av_audio::core_engine::decode::{decode_file, DecodeRegistry};
use tpt_av_audio::timeline::{AssetId, AudioAsset, Clip, Session};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (wav, json) = match args.as_slice() {
        [wav, json] => (wav.as_str(), json.as_str()),
        _ => return Err("usage: cookbook_session_file <audio.wav> <session.json>".into()),
    };

    let decoded = decode_file(&DecodeRegistry::with_builtins(), Path::new(wav))?;
    let frames = decoded.frames();

    let mut session = Session::new("session file demo", decoded.sample_rate);
    let asset = session.register_asset(AudioAsset {
        id: AssetId(0),
        file_path: wav.into(),
        duration_frames: frames,
        sample_rate: decoded.sample_rate,
        channels: decoded.channels,
    });
    let track = session.add_track("voice");
    let clip_id = session.generate_clip_id();
    session
        .track_mut(track)
        .ok_or("track was just created")?
        .insert_clip(Clip::new(clip_id, asset, 0, frames).with_fades(480, 480));

    session.save(json)?;
    println!("wrote {json} ({frames} frames of {wav})");
    Ok(())
}
