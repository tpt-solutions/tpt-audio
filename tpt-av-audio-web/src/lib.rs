//! Browser preview for tpt-audio: the engine compiled to WebAssembly.
//!
//! The wasm exports are thin wrappers over [`project::Project`]. Frame counts
//! and times are `f64` on the JavaScript side, since `u64` would surface as
//! `BigInt`. Ids are `u32`, which covers any session a browser can hold.

use wasm_bindgen::prelude::*;

pub mod project;

use project::{decode_wav_bytes, Project};
use tpt_av_audio_utils::AudioError;

fn js_error(error: AudioError) -> JsValue {
    JsValue::from_str(&error.to_string())
}

fn frame(value: f64) -> Result<u64, JsValue> {
    if value.is_finite() && (0.0..=9_007_199_254_740_991.0).contains(&value) {
        Ok(value as u64)
    } else {
        Err(JsValue::from_str(
            "frame must be a non-negative whole number",
        ))
    }
}

/// One preview session. The AudioWorklet and the main thread each hold one.
#[wasm_bindgen]
pub struct Preview {
    inner: Project,
}

#[wasm_bindgen]
impl Preview {
    /// `block_frames` is the render quantum: 128 for an AudioWorklet.
    #[wasm_bindgen(constructor)]
    pub fn new(sample_rate: u32, block_frames: usize, channels: u16) -> Result<Preview, JsValue> {
        Ok(Preview {
            inner: Project::new(sample_rate, block_frames, channels).map_err(js_error)?,
        })
    }

    /// Registers interleaved `f32` samples as an asset and returns its id.
    pub fn add_asset(
        &mut self,
        sample_rate: u32,
        channels: u16,
        data: &[f32],
    ) -> Result<u32, JsValue> {
        let id = self
            .inner
            .add_asset(sample_rate, channels, data.to_vec())
            .map_err(js_error)?;
        u32::try_from(id).map_err(|_| JsValue::from_str("asset id overflow"))
    }

    /// Adds an empty track and returns its id.
    pub fn add_track(&mut self) -> Result<u32, JsValue> {
        u32::try_from(self.inner.add_track()).map_err(|_| JsValue::from_str("track id overflow"))
    }

    /// Places a clip of `asset` on `track`. Returns the clip id.
    pub fn add_clip(
        &mut self,
        track: u32,
        asset: u32,
        start: f64,
        duration: f64,
    ) -> Result<u32, JsValue> {
        let id = self
            .inner
            .add_clip(
                u64::from(track),
                u64::from(asset),
                frame(start)?,
                frame(duration)?,
            )
            .map_err(js_error)?;
        u32::try_from(id).map_err(|_| JsValue::from_str("clip id overflow"))
    }

    /// Moves a clip to a new start frame, as one undoable edit.
    pub fn move_clip(&mut self, track: u32, clip: u32, to: f64) -> Result<(), JsValue> {
        self.inner
            .move_clip(u64::from(track), u64::from(clip), frame(to)?)
            .map_err(js_error)
    }

    /// Removes a clip, as one undoable edit.
    pub fn remove_clip(&mut self, track: u32, clip: u32) -> Result<(), JsValue> {
        self.inner
            .remove_clip(u64::from(track), u64::from(clip))
            .map_err(js_error)
    }

    pub fn undo(&mut self) -> Result<bool, JsValue> {
        self.inner.undo().map_err(js_error)
    }

    pub fn redo(&mut self) -> Result<bool, JsValue> {
        self.inner.redo().map_err(js_error)
    }

    pub fn can_undo(&self) -> bool {
        self.inner.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.inner.can_redo()
    }

    pub fn seek(&mut self, frame_index: f64) -> Result<(), JsValue> {
        self.inner.seek(frame(frame_index)?);
        Ok(())
    }

    /// The playhead, in frames.
    pub fn position(&self) -> f64 {
        self.inner.position() as f64
    }

    /// Renders one block into the output buffer. Does not allocate.
    pub fn render(&mut self) -> Result<(), JsValue> {
        self.inner.render().map_err(js_error)
    }

    /// Address of the output buffer in wasm memory. Read it through a
    /// `Float32Array` over `memory.buffer`, and recreate the view if the
    /// memory grows.
    pub fn output_ptr(&self) -> usize {
        self.inner.output().as_ptr() as usize
    }

    /// Length of the output buffer, in samples (`block_frames * channels`).
    pub fn output_len(&self) -> usize {
        self.inner.output().len()
    }

    /// A copy of the last rendered block, interleaved. Works without a view
    /// over wasm memory, so it suits Node tests.
    pub fn output(&self) -> Vec<f32> {
        self.inner.output().to_vec()
    }

    /// The session as JSON, for drawing the timeline.
    pub fn session_json(&self) -> Result<String, JsValue> {
        self.inner.session_json().map_err(js_error)
    }

    /// Min and max per column, as `[min0, max0, min1, max1, ...]`.
    pub fn waveform(&self, asset: u32, columns: usize) -> Result<Vec<f32>, JsValue> {
        self.inner
            .waveform(u64::from(asset), columns)
            .map_err(js_error)
    }

    /// Renders the whole session to a file's bytes: `pcm16`, `pcm24`,
    /// `float32`, `flac16`, or `flac24`.
    pub fn export(&self, format: &str) -> Result<Vec<u8>, JsValue> {
        self.inner.export(format).map_err(js_error)
    }
}

/// Decoded audio returned by [`decode_wav`].
#[wasm_bindgen]
pub struct DecodedWav {
    sample_rate: u32,
    channels: u16,
    data: Vec<f32>,
}

#[wasm_bindgen]
impl DecodedWav {
    #[wasm_bindgen(getter)]
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    #[wasm_bindgen(getter)]
    pub fn channels(&self) -> u16 {
        self.channels
    }

    /// Interleaved samples in `[-1, 1]`, copied out as a `Float32Array`.
    pub fn samples(&self) -> Vec<f32> {
        self.data.clone()
    }
}

/// Decodes WAV bytes (for example, a `File` read with `arrayBuffer()`).
#[wasm_bindgen]
pub fn decode_wav(bytes: &[u8]) -> Result<DecodedWav, JsValue> {
    let decoded = decode_wav_bytes(bytes).map_err(js_error)?;
    Ok(DecodedWav {
        sample_rate: decoded.sample_rate,
        channels: decoded.channels,
        data: decoded.data,
    })
}
