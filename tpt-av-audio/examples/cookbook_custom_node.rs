//! Cookbook: write a custom `AudioNode` and run it in a graph.
//!
//! A sine generator feeds a hard clipper. Any type implementing `AudioNode`
//! can sit in the graph the same way, so this is the pattern for custom DSP.
//!
//! ```text
//! cargo run -p tpt-av-audio --example cookbook_custom_node
//! ```

use std::error::Error;
use std::f32::consts::PI;

use tpt_av_audio::core_engine::{AudioGraph, AudioNode};
use tpt_av_audio::utils::{AudioBuffer, AudioError};

const RATE: f32 = 48_000.0;
const CHANNELS: u16 = 2;

/// Generator: a sine tone written to every channel.
struct SineSource {
    phase: f32,
    step: f32,
    amplitude: f32,
}

impl AudioNode for SineSource {
    fn process(&mut self, buffer: &mut AudioBuffer) -> Result<(), AudioError> {
        for frame in 0..buffer.frames {
            let v = (self.phase * 2.0 * PI).sin() * self.amplitude;
            self.phase = (self.phase + self.step) % 1.0;
            for ch in 0..buffer.channels as usize {
                buffer.data[frame * buffer.channels as usize + ch] = v;
            }
        }
        Ok(())
    }

    fn input_channels(&self) -> u16 {
        0
    }

    fn output_channels(&self) -> u16 {
        CHANNELS
    }

    fn name(&self) -> &str {
        "sine-source"
    }
}

/// Effect: clamps every sample to `±threshold`.
struct HardClipper {
    threshold: f32,
}

impl AudioNode for HardClipper {
    fn process(&mut self, buffer: &mut AudioBuffer) -> Result<(), AudioError> {
        for s in buffer.data.iter_mut() {
            *s = s.clamp(-self.threshold, self.threshold);
        }
        Ok(())
    }

    fn input_channels(&self) -> u16 {
        CHANNELS
    }

    fn output_channels(&self) -> u16 {
        CHANNELS
    }

    fn name(&self) -> &str {
        "hard-clipper"
    }
}

fn peak(buffer: &AudioBuffer) -> f32 {
    buffer.data.iter().fold(0.0f32, |p, s| p.max(s.abs()))
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut graph = AudioGraph::new();
    let source = graph.add_node(Box::new(SineSource {
        phase: 0.0,
        step: 440.0 / RATE,
        amplitude: 0.9,
    }));
    let clipper = graph.add_node(Box::new(HardClipper { threshold: 0.5 }));
    graph.connect(source, clipper)?;
    graph.prepare()?;

    let mut buffer = AudioBuffer::new(512, CHANNELS);
    graph.process(&mut buffer)?;
    println!(
        "one 512-frame block: peak {:.3} (clipper threshold 0.5)",
        peak(&buffer)
    );
    Ok(())
}
