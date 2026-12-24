//! Offline rendering: session → WAV file, no audio device needed.

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::sync::Arc;

use tpt_av_audio_core::decode::decode_file;
use tpt_av_audio_core::{AssetPcm, AssetStore, DecodeRegistry, TimelineRenderer, TimelineState};
use tpt_av_audio_timeline::Session;
use tpt_av_audio_utils::flac::{FlacSpec, FlacWriter};
use tpt_av_audio_utils::wav::{container_for_data_bytes, SampleFormat, WavSpec, WavWriter};
use tpt_av_audio_utils::{AudioBuffer, AudioError};

/// Output format for the offline WAV renderer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WavExportFormat {
    /// 16-bit PCM (the default: universally compatible).
    #[default]
    Pcm16,
    /// 24-bit PCM.
    Pcm24,
    /// 32-bit IEEE float (full engine precision, no quantization).
    Float32,
}

/// Every format an offline render or convert can write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportFormat {
    /// 16-bit WAV (the default: universally compatible).
    #[default]
    Pcm16,
    /// 24-bit WAV.
    Pcm24,
    /// 32-bit IEEE float WAV.
    Float32,
    /// 16-bit FLAC: lossless, typically about half the size of 16-bit WAV.
    Flac16,
    /// 24-bit FLAC: lossless.
    Flac24,
}

impl From<WavExportFormat> for ExportFormat {
    fn from(format: WavExportFormat) -> Self {
        match format {
            WavExportFormat::Pcm16 => Self::Pcm16,
            WavExportFormat::Pcm24 => Self::Pcm24,
            WavExportFormat::Float32 => Self::Float32,
        }
    }
}

enum SinkInner {
    Wav(WavWriter<BufWriter<File>>),
    Flac(FlacWriter<BufWriter<File>>),
}

/// Streams interleaved `f32` audio into a WAV or FLAC file, quantizing as the
/// chosen format requires. WAV's container (RIFF or RF64) is chosen up front
/// from `total_frames`, so a long export never writes an invalid RIFF header.
pub struct AudioFileSink {
    format: ExportFormat,
    inner: SinkInner,
}

impl AudioFileSink {
    /// Creates `path` for `format`. `total_frames` is needed only by WAV, to
    /// pick its container before any audio is written.
    pub fn create(
        path: impl AsRef<Path>,
        format: ExportFormat,
        channels: u16,
        sample_rate: u32,
        total_frames: u64,
    ) -> Result<Self, AudioError> {
        let inner = match format {
            ExportFormat::Flac16 => SinkInner::Flac(FlacWriter::create(
                path,
                FlacSpec {
                    channels,
                    sample_rate,
                    bits_per_sample: 16,
                },
            )?),
            ExportFormat::Flac24 => SinkInner::Flac(FlacWriter::create(
                path,
                FlacSpec {
                    channels,
                    sample_rate,
                    bits_per_sample: 24,
                },
            )?),
            wav => {
                let (bits_per_sample, sample_format) = match wav {
                    ExportFormat::Pcm16 => (16, SampleFormat::Int),
                    ExportFormat::Pcm24 => (24, SampleFormat::Int),
                    _ => (32, SampleFormat::Float),
                };
                let spec = WavSpec {
                    channels,
                    sample_rate,
                    bits_per_sample,
                    sample_format,
                };
                let data_bytes =
                    total_frames * u64::from(channels) * u64::from(bits_per_sample / 8);
                SinkInner::Wav(WavWriter::create_with_container(
                    path,
                    spec,
                    container_for_data_bytes(data_bytes),
                )?)
            }
        };
        Ok(Self { format, inner })
    }

    /// Appends interleaved samples. Values outside `-1.0..=1.0` are clamped.
    pub fn write(&mut self, samples: &[f32]) -> Result<(), AudioError> {
        for &sample in samples {
            let s = sample.clamp(-1.0, 1.0);
            match (&mut self.inner, self.format) {
                (SinkInner::Wav(w), ExportFormat::Pcm16) => {
                    w.write_sample((s * 32_767.0) as i16)?;
                }
                (SinkInner::Wav(w), ExportFormat::Pcm24) => {
                    w.write_sample((s * 8_388_607.0) as i32)?;
                }
                (SinkInner::Wav(w), _) => w.write_sample(s)?,
                (SinkInner::Flac(w), ExportFormat::Flac24) => {
                    w.write_sample((s * 8_388_607.0) as i32)?;
                }
                (SinkInner::Flac(w), _) => w.write_sample((s * 32_767.0) as i32)?,
            }
        }
        Ok(())
    }

    /// Completes the file. Call this exactly once, after the last `write`.
    pub fn finish(self) -> Result<(), AudioError> {
        match self.inner {
            SinkInner::Wav(w) => w.finalize().map(|_| ()),
            SinkInner::Flac(w) => w.finalize().map(|_| ()),
        }
    }
}

/// Renders `session` (decoding every registered asset through the default
/// [`DecodeRegistry`]) and writes the mix to `output` as 16-bit PCM WAV.
///
/// Asset `file_path`s are resolved as-is (make them absolute or relative to
/// the process CWD; [`Session::save`]/[`Session::load`] round-trips them).
pub fn render_session_to_wav(
    session: &Session,
    output: impl AsRef<Path>,
) -> Result<(), AudioError> {
    render_session_to_wav_opts(session, output, WavExportFormat::default())
}

/// [`render_session_to_wav`] with an explicit output format.
pub fn render_session_to_wav_opts(
    session: &Session,
    output: impl AsRef<Path>,
    format: WavExportFormat,
) -> Result<(), AudioError> {
    render_session_to_file(session, output, format.into())
}

/// [`render_session_to_wav_opts`] for any [`ExportFormat`], including FLAC.
pub fn render_session_to_file(
    session: &Session,
    output: impl AsRef<Path>,
    format: ExportFormat,
) -> Result<(), AudioError> {
    let store = Arc::new(AssetStore::new());
    let registry = DecodeRegistry::with_builtins();
    for asset in &session.assets {
        let decoded = decode_file(&registry, &asset.file_path)?;
        store.insert(
            asset.id,
            AssetPcm {
                sample_rate: decoded.sample_rate,
                channels: decoded.channels,
                data: decoded.data,
            },
        );
    }
    render_with_store_to(session, store, output, format)
}

/// Renders `session` using an already-populated [`AssetStore`] (synthetic
/// audio, preloaded caches) and writes the mix to `output` as 16-bit PCM.
pub fn render_with_store(
    session: &Session,
    store: Arc<AssetStore>,
    output: impl AsRef<Path>,
) -> Result<(), AudioError> {
    render_with_store_opts(session, store, output, WavExportFormat::default())
}

/// [`render_with_store`] with an explicit output format.
pub fn render_with_store_opts(
    session: &Session,
    store: Arc<AssetStore>,
    output: impl AsRef<Path>,
    format: WavExportFormat,
) -> Result<(), AudioError> {
    render_with_store_to(session, store, output, format.into())
}

/// [`render_with_store`] for any [`ExportFormat`], including FLAC.
pub fn render_with_store_to(
    session: &Session,
    store: Arc<AssetStore>,
    output: impl AsRef<Path>,
    format: ExportFormat,
) -> Result<(), AudioError> {
    const CHANNELS: u16 = 2;
    const BUFFER_FRAMES: usize = 1_024;

    let state = Arc::new(TimelineState::new(session.clone()));
    let mut renderer = TimelineRenderer::new(Arc::clone(&state), store);
    renderer.prepare(BUFFER_FRAMES, CHANNELS);

    let total = session.duration_frames();
    let mut sink = AudioFileSink::create(output, format, CHANNELS, session.sample_rate, total)?;

    let mut buffer = AudioBuffer::new(BUFFER_FRAMES, CHANNELS);
    while renderer.position() < total {
        // Compute the tail BEFORE rendering: render() advances the playhead.
        // Trim so the file ends exactly at the session duration instead of
        // at a buffer boundary.
        let frames_to_write = ((total - renderer.position()).min(buffer.frames as u64)) as usize;
        renderer.render(&mut buffer)?;
        sink.write(&buffer.data[..frames_to_write * CHANNELS as usize])?;
    }
    sink.finish()
}

/// Counts the problems a render of `session` would hit (`errors`) and the
/// clips that read past the end of their source (`warnings`). Synthetic assets
/// (`scheme://` paths) are not checked on disk.
pub fn session_problem_counts(session: &Session) -> (u32, u32) {
    let mut errors = 0u32;
    let mut warnings = 0u32;
    for track in &session.tracks {
        for clip in &track.clips {
            let Some(asset) = session.asset(clip.asset_id) else {
                errors += 1;
                continue;
            };
            let synthetic = asset.file_path.to_string_lossy().contains("://");
            if !synthetic && !asset.file_path.exists() {
                errors += 1;
            }
            if clip.source_offset + clip.duration_frames > asset.duration_frames {
                warnings += 1;
            }
        }
    }
    (errors, warnings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tpt_av_audio_timeline::{Clip, TrackId};

    fn tone_session() -> (Session, AssetStore) {
        let mut session = Session::new("offline", 48_000);
        let asset_id = session.register_asset(tpt_av_audio_timeline::AudioAsset {
            id: tpt_av_audio_timeline::AssetId(0),
            file_path: "synth://tone".into(),
            duration_frames: 4_800,
            sample_rate: 48_000,
            channels: 2,
        });
        let track = session.add_track("tone");
        let clip_id = session.generate_clip_id();
        session
            .track_mut(TrackId(track.0))
            .unwrap()
            .insert_clip(Clip::new(clip_id, asset_id, 0, 4_800));

        let store = AssetStore::new();
        store.insert(
            asset_id,
            AssetPcm {
                sample_rate: 48_000,
                channels: 2,
                data: vec![0.5; 9_600],
            },
        );
        (session, store)
    }

    #[test]
    fn renders_synth_session_to_wav() {
        let (session, store) = tone_session();

        let dir = std::env::temp_dir().join("tpt-av-audio-offline-tests");
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("offline.wav");
        render_with_store(&session, Arc::new(store), &out).unwrap();

        // Peak matches the synthesized amplitude (0.5), quantized to i16.
        let mut reader = tpt_av_audio_utils::wav::WavReader::open(&out).unwrap();
        let peak: f32 = reader
            .samples::<i16>()
            .map(|s| s.unwrap().abs() as f32 / 32_768.0)
            .fold(0.0f32, f32::max);
        assert!((peak - 0.5).abs() < 1e-3);
        let _ = std::fs::remove_file(&out);
    }

    #[test]
    fn exports_24_bit_and_float() {
        let dir = std::env::temp_dir().join("tpt-av-audio-offline-tests");
        std::fs::create_dir_all(&dir).unwrap();

        for (format, expected_bits) in [
            (WavExportFormat::Pcm24, 24u16),
            (WavExportFormat::Float32, 32),
        ] {
            let (session, store) = tone_session();

            let out = dir.join(format!("{expected_bits}_export.wav"));
            render_with_store_opts(&session, Arc::new(store), &out, format).unwrap();

            let reader = tpt_av_audio_utils::wav::WavReader::open(&out).unwrap();
            assert_eq!(reader.spec().bits_per_sample, expected_bits);
            assert_eq!(reader.duration(), 4_800);
            let _ = std::fs::remove_file(&out);
        }
    }

    #[test]
    fn flac_export_writes_a_flac_stream() {
        let dir = std::env::temp_dir().join("tpt-av-audio-offline-tests");
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("export.flac");
        let (session, store) = tone_session();
        render_with_store_to(&session, Arc::new(store), &out, ExportFormat::Flac24).unwrap();

        let bytes = std::fs::read(&out).unwrap();
        assert_eq!(&bytes[0..4], b"fLaC");
        // STREAMINFO's packed word: bits_per_sample - 1 sits at bit 36.
        let packed = u64::from_be_bytes(bytes[18..26].try_into().unwrap());
        assert_eq!((packed >> 36) & 0x1F, 23, "24-bit stream");
        assert_eq!(packed & ((1 << 36) - 1), 4_800, "total samples per channel");
        let _ = std::fs::remove_file(&out);
    }

    /// Decodes a FLAC export and the matching 16-bit WAV through the same
    /// decoder path: the samples must be identical, bit for bit.
    #[cfg(feature = "cadence")]
    #[test]
    fn flac16_export_decodes_to_the_same_samples_as_pcm16_wav() {
        let dir = std::env::temp_dir().join("tpt-av-audio-offline-tests");
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("roundtrip_ref.wav");
        let flac = dir.join("roundtrip.flac");
        let (session, store) = tone_session();
        let store = Arc::new(store);
        render_with_store_to(&session, Arc::clone(&store), &wav, ExportFormat::Pcm16).unwrap();
        render_with_store_to(&session, store, &flac, ExportFormat::Flac16).unwrap();

        let registry = DecodeRegistry::with_builtins();
        let from_wav = decode_file(&registry, &wav).unwrap();
        let from_flac = decode_file(&registry, &flac).unwrap();
        assert_eq!(from_flac.sample_rate, from_wav.sample_rate);
        assert_eq!(from_flac.channels, from_wav.channels);
        assert_eq!(from_flac.frames(), 4_800);
        assert_eq!(from_flac.data, from_wav.data);
        let _ = std::fs::remove_file(&wav);
        let _ = std::fs::remove_file(&flac);
    }

    /// FNV-1a 64-bit: tiny, dependency-free, and identical on every platform.
    fn fnv1a64(bytes: &[u8]) -> u64 {
        bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
            (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
        })
    }

    /// Renders a fixed reference session (two tracks, overlapping and faded
    /// clips, a source offset) to PCM16 WAV bytes. Only `+ - * /` are used on
    /// the sample path, so the output does not depend on platform math libraries.
    fn golden_render_bytes(tag: &str) -> Vec<u8> {
        const FRAMES: usize = 4_800;
        let mut data = Vec::with_capacity(FRAMES * 2);
        for i in 0..FRAMES {
            let v = (i as f32 / FRAMES as f32) * 0.5 - 0.25;
            data.push(v);
            data.push(-v);
        }
        let store = Arc::new(AssetStore::new());
        store.insert(
            tpt_av_audio_timeline::AssetId(1),
            AssetPcm {
                sample_rate: 48_000,
                channels: 2,
                data,
            },
        );

        let mut session = Session::new("golden", 48_000);
        session.assets.push(tpt_av_audio_timeline::AudioAsset {
            id: tpt_av_audio_timeline::AssetId(1),
            file_path: "synth://ramp".into(),
            duration_frames: FRAMES as u64,
            sample_rate: 48_000,
            channels: 2,
        });
        let track_a = session.add_track("a");
        let track_b = session.add_track("b");
        let asset = tpt_av_audio_timeline::AssetId(1);
        let c1 = session.generate_clip_id();
        let c2 = session.generate_clip_id();
        let c3 = session.generate_clip_id();
        session
            .track_mut(track_a)
            .unwrap()
            .insert_clip(Clip::new(c1, asset, 0, 3_000).with_fades(200, 200));
        session
            .track_mut(track_a)
            .unwrap()
            .insert_clip(Clip::new(c2, asset, 3_000, 1_800).with_fades(0, 400));
        session
            .track_mut(track_b)
            .unwrap()
            .insert_clip(Clip::new(c3, asset, 1_000, 2_000).with_source_offset(500));

        let path = std::env::temp_dir().join(format!("tpt-av-audio-golden-{tag}.wav"));
        render_with_store_opts(&session, store, &path, WavExportFormat::Pcm16).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        bytes
    }

    /// Hash of the reference render, captured from this build. If the DSP
    /// output changes on purpose, update this value in the same commit and
    /// note the reason in the CHANGELOG.
    const GOLDEN_PCM16_FNV1A: u64 = 0x1485_395e_f732_1c67;

    #[test]
    fn golden_render_matches_reference_hash() {
        let hash = fnv1a64(&golden_render_bytes("hash"));
        assert_eq!(
            hash, GOLDEN_PCM16_FNV1A,
            "golden render hash is {hash:#018x}; update GOLDEN_PCM16_FNV1A if the change is intended"
        );
    }

    #[test]
    fn golden_render_is_deterministic() {
        assert_eq!(golden_render_bytes("det-a"), golden_render_bytes("det-b"));
    }
}
