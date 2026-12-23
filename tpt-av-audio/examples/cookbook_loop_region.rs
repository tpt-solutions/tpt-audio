//! Cookbook: loop a short source inside a longer clip.
//!
//! A 4-frame source is looped across a 10-frame clip by setting a loop
//! region. The output repeats the source, so the values below show the loop.
//!
//! ```text
//! cargo run -p tpt-av-audio --example cookbook_loop_region
//! ```

use tpt_av_audio::timeline::{Clip, Session};
use tpt_av_audio::utils::AudioBuffer;
use tpt_av_audio::Engine;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Mono engine so each output frame is one value.
    let mut engine = Engine::new(Session::new("loop-demo", 48_000), 16, 1)?;

    // Four distinct frames so the repeats are easy to see.
    let asset = engine.insert_pcm("synth://ramp4", 48_000, 1, vec![0.1, 0.2, 0.3, 0.4])?;

    let mut session = engine.session();
    let track = session.add_track("loop");
    let clip_id = session.generate_clip_id();
    let mut clip = Clip::new(clip_id, asset, 0, 10);
    clip.set_loop_region(0, 4)?;
    session
        .track_mut(track)
        .ok_or("track was just created")?
        .insert_clip(clip);
    engine.set_session(session);

    let mut out = AudioBuffer::new(16, 1);
    engine.render(&mut out)?;
    let values: Vec<String> = out.data[..10].iter().map(|v| format!("{v:.1}")).collect();
    println!("clip of 10 frames, loop region [0, 4):");
    println!("  {}", values.join(" "));
    Ok(())
}
