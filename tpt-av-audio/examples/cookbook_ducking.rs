//! Cookbook: duck background music under a voice-over.
//!
//! The voice is the sidechain key. While it is loud, the music bus is turned
//! down; when it stops, the music comes back up. Blocks are 512 frames.
//!
//! ```text
//! cargo run -p tpt-av-audio --example cookbook_ducking
//! ```

use tpt_av_audio::utils::AudioBuffer;
use tpt_av_audio_plugin::bus::SidechainDucker;

const BLOCK: usize = 512;
const BLOCKS: usize = 10;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Threshold 0.2 on the key level; ducking amount 0.6 (at most -60% gain).
    let mut ducker = SidechainDucker::new(0.2, 0.6);
    // Quick smoothing so the example reacts within a few blocks.
    ducker.smoothing = 0.3;

    let mut music = AudioBuffer::new(BLOCK, 2);
    let mut voice = AudioBuffer::new(BLOCK, 2);

    println!("block  voice  music-gain  music-peak");
    for block in 0..BLOCKS {
        // Voice speaks in blocks 3 to 6.
        let voice_level = if (3..=6).contains(&block) { 0.7 } else { 0.0 };
        for frame in 0..BLOCK {
            voice.write_frame(frame, &[voice_level, voice_level])?;
            music.write_frame(frame, &[0.5, 0.5])?; // steady background music
        }

        ducker.process(&mut music, &voice);
        println!(
            "{block:>5}  {voice_level:>5.2}  {:>11.3}  {:>10.3}",
            ducker.current_gain(),
            music.peak()
        );
    }
    Ok(())
}
