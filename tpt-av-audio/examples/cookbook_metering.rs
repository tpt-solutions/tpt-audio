//! Cookbook: read live peak and RMS levels with `MeterNode`.
//!
//! Feeds three seconds of a tone at rising amplitude through a meter and
//! prints the levels once per second. No audio device is needed.
//!
//! ```text
//! cargo run -p tpt-av-audio --example cookbook_metering
//! ```

use std::error::Error;
use std::f32::consts::PI;

use tpt_av_audio::core_engine::dsp::meter::MeterNode;
use tpt_av_audio::core_engine::AudioNode;
use tpt_av_audio::utils::AudioBuffer;

const RATE: f32 = 48_000.0;
const BLOCK: usize = 512;

fn dbfs(x: f32) -> String {
    if x <= 0.0 {
        "-inf".to_string()
    } else {
        format!("{:.1}", 20.0 * x.log10())
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    // `MeterNode` is a pass-through: it measures the signal and leaves it unchanged.
    let (mut meter_node, meter) = MeterNode::new(2);
    let mut buffer = AudioBuffer::new(BLOCK, 2);
    let mut phase = 0.0f32;
    let mut frame_index = 0usize;

    for second in 0..3 {
        let amplitude = [0.1f32, 0.4, 0.9][second];
        // Whole blocks until at least one second of audio has passed.
        let blocks = (RATE as usize).div_ceil(BLOCK);
        for _ in 0..blocks {
            for frame in 0..BLOCK {
                let v = (phase * 2.0 * PI).sin() * amplitude;
                phase = (phase + 1_000.0 / RATE) % 1.0;
                buffer.write_frame(frame, &[v, v])?;
            }
            meter_node.process(&mut buffer)?;
            frame_index += BLOCK;
        }
        println!(
            "t={}s  amplitude {:.1}  peak {} dBFS  rms {} dBFS",
            second + 1,
            amplitude,
            dbfs(meter.peak()),
            dbfs(meter.rms())
        );
    }
    println!("processed {frame_index} frames");
    Ok(())
}
