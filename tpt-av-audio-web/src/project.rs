//! The preview engine in plain Rust, with no JavaScript types.
//!
//! The browser runs one [`Project`] in the AudioWorklet, which renders blocks,
//! and an identical one on the main thread, which exports and draws the UI.
//! Both receive the same commands, and ids are minted deterministically, so
//! the two stay in step without ids crossing the boundary.
//!
//! Block rendering allocates nothing: the output lives in a buffer that
//! [`Project::new`] sizes once.

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::Arc;

use tpt_av_audio_core::{AssetPcm, AssetStore, TimelineRenderer, TimelineState, WaveformOverview};
use tpt_av_audio_timeline::{
    AssetId, AudioAsset, Clip, ClipId, Edit, History, InsertClipEdit, MoveClipEdit, RemoveClipEdit,
    Session, TrackId,
};
use tpt_av_audio_utils::flac::{FlacSpec, FlacWriter};
use tpt_av_audio_utils::wav::{SampleFormat, WavReader, WavSpec, WavWriter};
use tpt_av_audio_utils::{AudioBuffer, AudioError};

/// Undo depth. Matches the native engine's default.
const HISTORY_LIMIT: usize = 100;
/// Frames per chunk when exporting. Export is not real-time, so this only
/// trades memory for loop overhead.
const EXPORT_CHUNK_FRAMES: usize = 1_024;

/// A preview session: timeline, assets, renderer, and undo history.
pub struct Project {
    state: Arc<TimelineState>,
    store: Arc<AssetStore>,
    renderer: TimelineRenderer,
    history: History,
    block_frames: usize,
    channels: u16,
    scratch: AudioBuffer,
    output: Vec<f32>,
}

fn invalid(message: impl Into<String>) -> AudioError {
    AudioError::InvalidConfig(message.into())
}

impl Project {
    /// Creates an empty project. Blocks are `block_frames` long, and both
    /// buffers are sized here so rendering never allocates.
    pub fn new(sample_rate: u32, block_frames: usize, channels: u16) -> Result<Self, AudioError> {
        if sample_rate == 0 {
            return Err(invalid("sample_rate must be greater than 0"));
        }
        if block_frames == 0 {
            return Err(invalid("block_frames must be greater than 0"));
        }
        if channels == 0 {
            return Err(invalid("channels must be greater than 0"));
        }
        let state = Arc::new(TimelineState::new(Session::new("preview", sample_rate)));
        let store = Arc::new(AssetStore::new());
        let mut renderer = TimelineRenderer::new(Arc::clone(&state), Arc::clone(&store));
        renderer.prepare(block_frames, channels);
        Ok(Self {
            state,
            store,
            renderer,
            history: History::new(HISTORY_LIMIT),
            block_frames,
            channels,
            scratch: AudioBuffer::new(block_frames, channels),
            output: vec![0.0; block_frames * usize::from(channels)],
        })
    }

    /// A copy of the current session.
    pub fn session(&self) -> Session {
        self.state.load_snapshot().session.clone()
    }

    /// Publishes a session and re-prepares the renderer for its shape.
    fn publish(&mut self, session: Session) {
        self.state.update(session);
        self.renderer.prepare(self.block_frames, self.channels);
    }

    /// Registers interleaved `f32` PCM as an asset and returns its id.
    pub fn add_asset(
        &mut self,
        sample_rate: u32,
        channels: u16,
        data: Vec<f32>,
    ) -> Result<u64, AudioError> {
        if sample_rate == 0 {
            return Err(invalid("asset sample_rate must be greater than 0"));
        }
        if channels == 0 || data.len() % usize::from(channels) != 0 {
            return Err(invalid(
                "asset data must be whole frames of the given channel count",
            ));
        }
        let mut session = self.session();
        let frames = (data.len() / usize::from(channels)) as u64;
        let name = format!("browser://asset-{}", session.assets.len() + 1);
        let id = session.register_asset(AudioAsset {
            id: AssetId(0),
            file_path: PathBuf::from(name),
            duration_frames: frames,
            sample_rate,
            channels,
        });
        self.store.insert(
            id,
            AssetPcm {
                sample_rate,
                channels,
                data,
            },
        );
        self.publish(session);
        Ok(id.0)
    }

    /// Adds an empty track named "Track N" and returns its id.
    pub fn add_track(&mut self) -> u64 {
        let mut session = self.session();
        let name = format!("Track {}", session.tracks.len() + 1);
        let id = session.add_track(&name);
        self.publish(session);
        id.0
    }

    /// Places a clip of `asset` on `track` as one undoable edit.
    pub fn add_clip(
        &mut self,
        track: u64,
        asset: u64,
        start_frame: u64,
        duration_frames: u64,
    ) -> Result<u64, AudioError> {
        if duration_frames == 0 {
            return Err(invalid("duration_frames must be greater than 0"));
        }
        let mut session = self.session();
        if session.asset(AssetId(asset)).is_none() {
            return Err(AudioError::AssetNotFound(asset));
        }
        // Mint the id on a snapshot and publish it, so the counter persists.
        let clip_id = session.generate_clip_id();
        self.publish(session);
        let clip = Clip::new(clip_id, AssetId(asset), start_frame, duration_frames);
        self.apply(Box::new(InsertClipEdit::new(TrackId(track), clip)))?;
        Ok(clip_id.0)
    }

    /// Moves a clip to `to_frame` on its track, as one undoable edit.
    pub fn move_clip(&mut self, track: u64, clip: u64, to_frame: u64) -> Result<(), AudioError> {
        self.apply(Box::new(MoveClipEdit::new(
            TrackId(track),
            ClipId(clip),
            to_frame,
        )))
    }

    /// Removes a clip from its track, as one undoable edit.
    pub fn remove_clip(&mut self, track: u64, clip: u64) -> Result<(), AudioError> {
        self.apply(Box::new(RemoveClipEdit::new(TrackId(track), ClipId(clip))))
    }

    fn apply(&mut self, edit: Box<dyn Edit>) -> Result<(), AudioError> {
        let mut session = self.session();
        self.history.apply(edit, &mut session)?;
        self.publish(session);
        Ok(())
    }

    /// Undoes the last edit. Returns false when there is nothing to undo.
    pub fn undo(&mut self) -> Result<bool, AudioError> {
        let mut session = self.session();
        let undone = self.history.undo(&mut session)?;
        if undone {
            self.publish(session);
        }
        Ok(undone)
    }

    /// Redoes the last undone edit. Returns false when there is nothing to redo.
    pub fn redo(&mut self) -> Result<bool, AudioError> {
        let mut session = self.session();
        let redone = self.history.redo(&mut session)?;
        if redone {
            self.publish(session);
        }
        Ok(redone)
    }

    /// Whether an undo is available.
    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    /// Whether a redo is available.
    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// Moves the playhead.
    pub fn seek(&mut self, frame: u64) {
        self.renderer.seek(frame);
    }

    /// The playhead, in frames.
    pub fn position(&self) -> u64 {
        self.renderer.position()
    }

    /// Renders the next block into the output buffer. Allocation-free.
    pub fn render(&mut self) -> Result<(), AudioError> {
        self.renderer.render(&mut self.scratch)?;
        self.output.copy_from_slice(&self.scratch.data);
        Ok(())
    }

    /// The most recent block, interleaved.
    pub fn output(&self) -> &[f32] {
        &self.output
    }

    /// The session as JSON, for drawing the timeline.
    pub fn session_json(&self) -> Result<String, AudioError> {
        serde_json::to_string(&self.session()).map_err(|e| invalid(format!("session JSON: {e}")))
    }

    /// Min and max per display column for an asset, as `[min0, max0, min1, max1, ...]`.
    pub fn waveform(&self, asset: u64, columns: usize) -> Result<Vec<f32>, AudioError> {
        if columns == 0 {
            return Err(invalid("columns must be greater than 0"));
        }
        let pcm = self
            .store
            .get(&AssetId(asset))
            .ok_or(AudioError::AssetNotFound(asset))?;
        let overview = WaveformOverview::from_pcm(&pcm, 200);
        let buckets = overview.bucket_count();
        let mut out = Vec::with_capacity(columns * 2);
        for column in 0..columns {
            let start = column * buckets / columns;
            let end = ((column + 1) * buckets / columns)
                .max(start + 1)
                .min(buckets);
            let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
            for bucket in start..end {
                let (min, max) = overview.min_max(bucket);
                lo = lo.min(min);
                hi = hi.max(max);
            }
            if !lo.is_finite() {
                lo = 0.0;
                hi = 0.0;
            }
            out.push(lo);
            out.push(hi);
        }
        Ok(out)
    }

    /// Renders the whole session to bytes in `format`: `pcm16`, `pcm24`,
    /// `float32`, `flac16`, or `flac24`.
    pub fn export(&self, format: &str) -> Result<Vec<u8>, AudioError> {
        render_to_bytes(
            &self.session(),
            Arc::clone(&self.store),
            self.channels,
            format,
        )
    }
}

/// Renders `session` in memory and returns the encoded file.
pub fn render_to_bytes(
    session: &Session,
    store: Arc<AssetStore>,
    channels: u16,
    format: &str,
) -> Result<Vec<u8>, AudioError> {
    enum Target {
        Wav(WavSpec),
        Flac(FlacSpec),
    }
    let (target, quantize_24): (Target, bool) = match format {
        "pcm16" => (
            Target::Wav(wav_spec(16, SampleFormat::Int, session, channels)),
            false,
        ),
        "pcm24" => (
            Target::Wav(wav_spec(24, SampleFormat::Int, session, channels)),
            true,
        ),
        "float32" => (
            Target::Wav(wav_spec(32, SampleFormat::Float, session, channels)),
            false,
        ),
        "flac16" => (Target::Flac(flac_spec(16, session, channels)), false),
        "flac24" => (Target::Flac(flac_spec(24, session, channels)), true),
        other => return Err(invalid(format!("unknown export format '{other}'"))),
    };

    let state = Arc::new(TimelineState::new(session.clone()));
    let mut renderer = TimelineRenderer::new(Arc::clone(&state), store);
    renderer.prepare(EXPORT_CHUNK_FRAMES, channels);
    let total = session.duration_frames();
    let mut buffer = AudioBuffer::new(EXPORT_CHUNK_FRAMES, channels);
    let ch = usize::from(channels);

    match target {
        Target::Wav(spec) => {
            let is_float = spec.sample_format == SampleFormat::Float;
            let mut writer = WavWriter::new(Cursor::new(Vec::new()), spec)?;
            while renderer.position() < total {
                let frames =
                    ((total - renderer.position()).min(EXPORT_CHUNK_FRAMES as u64)) as usize;
                renderer.render(&mut buffer)?;
                for &raw in &buffer.data[..frames * ch] {
                    let s = raw.clamp(-1.0, 1.0);
                    if is_float {
                        writer.write_sample(s)?;
                    } else if quantize_24 {
                        writer.write_sample((s * 8_388_607.0) as i32)?;
                    } else {
                        writer.write_sample((s * 32_767.0) as i16)?;
                    }
                }
            }
            Ok(writer.finalize()?.into_inner())
        }
        Target::Flac(spec) => {
            let mut writer = FlacWriter::new(Cursor::new(Vec::new()), spec)?;
            while renderer.position() < total {
                let frames =
                    ((total - renderer.position()).min(EXPORT_CHUNK_FRAMES as u64)) as usize;
                renderer.render(&mut buffer)?;
                for &raw in &buffer.data[..frames * ch] {
                    let s = raw.clamp(-1.0, 1.0);
                    let q = if quantize_24 {
                        (s * 8_388_607.0) as i32
                    } else {
                        (s * 32_767.0) as i32
                    };
                    writer.write_sample(q)?;
                }
            }
            Ok(writer.finalize()?.into_inner())
        }
    }
}

fn wav_spec(bits: u16, sample_format: SampleFormat, session: &Session, channels: u16) -> WavSpec {
    WavSpec {
        channels,
        sample_rate: session.sample_rate,
        bits_per_sample: bits,
        sample_format,
    }
}

fn flac_spec(bits: u16, session: &Session, channels: u16) -> FlacSpec {
    FlacSpec {
        channels,
        sample_rate: session.sample_rate,
        bits_per_sample: bits,
    }
}

/// A decoded WAV file: interleaved `f32` samples in `[-1, 1]`.
pub struct DecodedWav {
    pub sample_rate: u32,
    pub channels: u16,
    pub data: Vec<f32>,
}

/// Decodes a WAV file held in memory. The browser decodes only WAV, so the
/// preview needs no file system.
pub fn decode_wav_bytes(bytes: &[u8]) -> Result<DecodedWav, AudioError> {
    let mut reader = WavReader::new(Cursor::new(bytes))?;
    let spec = reader.spec();
    let data: Vec<f32> = match (spec.sample_format, spec.bits_per_sample) {
        (SampleFormat::Float, 32) => reader.samples::<f32>().collect::<Result<_, _>>()?,
        (SampleFormat::Int, 8) => reader
            .samples::<i8>()
            .map(|s| s.map(|v| f32::from(v) / 128.0))
            .collect::<Result<_, _>>()?,
        (SampleFormat::Int, 16) => reader
            .samples::<i16>()
            .map(|s| s.map(|v| f32::from(v) / 32_768.0))
            .collect::<Result<_, _>>()?,
        (SampleFormat::Int, 24) => reader
            .samples::<i32>()
            .map(|s| s.map(|v| v as f32 / 8_388_608.0))
            .collect::<Result<_, _>>()?,
        (SampleFormat::Int, 32) => reader
            .samples::<i32>()
            .map(|s| s.map(|v| v as f32 / 2_147_483_648.0))
            .collect::<Result<_, _>>()?,
        (format, bits) => {
            return Err(AudioError::Unsupported(format!(
            "WAV sample format {format:?} at {bits} bits is not supported in the browser preview"
        )))
        }
    };
    Ok(DecodedWav {
        sample_rate: spec.sample_rate,
        channels: spec.channels,
        data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone_wav(frames: usize, channels: u16, sample_rate: u32, level: i16) -> Vec<u8> {
        let spec = WavSpec {
            channels,
            sample_rate,
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
        };
        let mut w = WavWriter::new(Cursor::new(Vec::new()), spec).unwrap();
        for _ in 0..frames * usize::from(channels) {
            w.write_sample(level).unwrap();
        }
        w.finalize().unwrap().into_inner()
    }

    fn project_with_clip(frames: u64) -> (Project, u64, u64, u64) {
        let mut p = Project::new(48_000, 128, 2).unwrap();
        let decoded = decode_wav_bytes(&tone_wav(frames as usize, 2, 48_000, 12_000)).unwrap();
        let asset = p
            .add_asset(decoded.sample_rate, decoded.channels, decoded.data)
            .unwrap();
        let track = p.add_track();
        let clip = p.add_clip(track, asset, 0, frames).unwrap();
        (p, track, asset, clip)
    }

    #[test]
    fn decodes_wav_bytes_to_normalized_samples() {
        let decoded = decode_wav_bytes(&tone_wav(10, 2, 44_100, 16_384)).unwrap();
        assert_eq!(decoded.sample_rate, 44_100);
        assert_eq!(decoded.channels, 2);
        assert_eq!(decoded.data.len(), 20);
        assert!((decoded.data[0] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn rejects_non_wav_bytes() {
        assert!(decode_wav_bytes(b"not a wav file at all").is_err());
    }

    #[test]
    fn rendered_clip_is_audible_and_silence_before_it() {
        let (mut p, track, asset, _) = project_with_clip(1_000);
        p.render().unwrap();
        assert!(p.output().iter().any(|s| s.abs() > 0.1));
        p.undo().unwrap();
        p.seek(0);
        p.render().unwrap();
        assert!(p.output().iter().all(|&s| s == 0.0));
        assert!(asset >= 1 && track >= 1);
    }

    #[test]
    fn position_advances_one_block_per_render() {
        let (mut p, _, _, _) = project_with_clip(1_000);
        p.render().unwrap();
        p.render().unwrap();
        assert_eq!(p.position(), 256);
    }

    #[test]
    fn edits_undo_and_redo_round_trip() {
        let (mut p, track, _, clip) = project_with_clip(1_000);
        assert!(p.can_undo());
        p.remove_clip(track, clip).unwrap();
        assert!(!p.session().tracks[0].clips.iter().any(|c| c.id.0 == clip));
        assert!(p.undo().unwrap());
        assert!(p.session().tracks[0].clips.iter().any(|c| c.id.0 == clip));
        assert!(p.redo().unwrap());
        assert!(!p.redo().unwrap());
    }

    #[test]
    fn clip_ids_are_deterministic_across_two_projects() {
        // The worklet and the main thread apply the same commands and must
        // mint the same ids. This is the invariant the browser design relies on.
        let mut a = Project::new(48_000, 128, 2).unwrap();
        let mut b = Project::new(48_000, 128, 2).unwrap();
        for p in [&mut a, &mut b] {
            let asset = p.add_asset(48_000, 1, vec![0.25; 500]).unwrap();
            let track = p.add_track();
            p.add_clip(track, asset, 0, 500).unwrap();
            p.add_clip(track, asset, 600, 500).unwrap();
        }
        assert_eq!(a.session_json().unwrap(), b.session_json().unwrap());
    }

    #[test]
    fn invalid_inputs_are_rejected() {
        assert!(Project::new(0, 128, 2).is_err());
        assert!(Project::new(48_000, 0, 2).is_err());
        let mut p = Project::new(48_000, 128, 2).unwrap();
        assert!(
            p.add_asset(48_000, 2, vec![0.0; 3]).is_err(),
            "partial frame"
        );
        let track = p.add_track();
        assert!(matches!(
            p.add_clip(track, 99, 0, 10),
            Err(AudioError::AssetNotFound(99))
        ));
        assert!(p.add_clip(track, 1, 0, 0).is_err());
    }

    #[test]
    fn waveform_columns_cover_the_signal() {
        let (p, _, asset, _) = project_with_clip(4_800);
        let peaks = p.waveform(asset, 40).unwrap();
        assert_eq!(peaks.len(), 80);
        assert!(peaks.chunks(2).all(|c| c[0] <= c[1]));
        assert!(peaks.iter().any(|v| v.abs() > 0.3));
    }

    #[test]
    fn exports_each_format_with_its_container_marker() {
        let (p, _, _, _) = project_with_clip(2_000);
        assert_eq!(&p.export("pcm16").unwrap()[0..4], b"RIFF");
        assert_eq!(&p.export("float32").unwrap()[0..4], b"RIFF");
        assert_eq!(&p.export("flac16").unwrap()[0..4], b"fLaC");
        assert_eq!(&p.export("flac24").unwrap()[0..4], b"fLaC");
        assert!(p.export("ogg").is_err());
    }

    #[test]
    fn pcm16_export_round_trips_through_the_decoder() {
        let (p, _, _, _) = project_with_clip(2_000);
        let bytes = p.export("pcm16").unwrap();
        let decoded = decode_wav_bytes(&bytes).unwrap();
        assert_eq!(decoded.channels, 2);
        assert_eq!(decoded.data.len(), 4_000);
        assert!(decoded.data.iter().any(|s| s.abs() > 0.3));
    }
}
