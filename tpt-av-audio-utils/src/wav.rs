//! Minimal WAV (RIFF/WAVE) reader and writer.
//!
//! This is not a general-purpose WAV library: it covers exactly the formats
//! this workspace produces and consumes without `cadence` enabled — 8/16-bit
//! integer PCM plus 24-bit integer PCM (3- or 4-byte container) and 32-bit
//! IEEE float, canonical (non-extensible) `fmt ` chunks, any channel count.
//! For decoding a broader range of real-world WAV files (extensible headers,
//! more exotic bit depths), see `tpt-av-cadence-wav`, opt-in via the
//! `cadence` feature elsewhere in the workspace.
//!
//! The API mirrors the shape of the `hound` crate it replaces (`WavSpec`,
//! `WavWriter::create`/`write_sample`/`finalize`, `WavReader::open`/`spec`/
//! `samples::<S>()`) purely so callers changed little when hound (an
//! Apache-2.0-only crate) was dropped from the dependency tree.

use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::marker::PhantomData;
use std::path::Path;

use crate::AudioError;

fn io_err(e: std::io::Error) -> AudioError {
    AudioError::Io(e)
}

fn decode_err(msg: impl Into<String>) -> AudioError {
    AudioError::Decode(msg.into())
}

/// Whether samples are stored as integers or IEEE floats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleFormat {
    Int,
    Float,
}

/// The format of a WAV file's audio data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WavSpec {
    pub channels: u16,
    pub sample_rate: u32,
    pub bits_per_sample: u16,
    pub sample_format: SampleFormat,
}

/// A PCM sample width `WavReader`/`WavWriter` can read or write.
pub trait WavSample: Copy {
    fn write<W: Write>(self, w: &mut W, spec: &WavSpec) -> Result<(), AudioError>;
    fn read<R: Read>(r: &mut R, spec: &WavSpec, container_bytes: u16) -> Result<Self, AudioError>;
}

fn read_exact<R: Read, const N: usize>(r: &mut R) -> Result<[u8; N], AudioError> {
    let mut buf = [0u8; N];
    r.read_exact(&mut buf).map_err(io_err)?;
    Ok(buf)
}

fn biased_i8<R: Read>(r: &mut R) -> Result<i8, AudioError> {
    let [b] = read_exact::<_, 1>(r)?;
    Ok((b as i16 - 128) as i8)
}

fn sign_extend_i24(bytes: [u8; 3]) -> i32 {
    let x = u32::from(bytes[0]) | (u32::from(bytes[1]) << 8) | (u32::from(bytes[2]) << 16);
    if x & (1 << 23) == 0 {
        x as i32
    } else {
        (x | 0xff_00_00_00) as i32
    }
}

impl WavSample for i8 {
    fn write<W: Write>(self, w: &mut W, spec: &WavSpec) -> Result<(), AudioError> {
        match spec.bits_per_sample {
            8 => w.write_all(&[((self as i16) + 128) as u8]).map_err(io_err),
            bits => Err(decode_err(format!("cannot write i8 sample at {bits} bits"))),
        }
    }

    fn read<R: Read>(r: &mut R, spec: &WavSpec, container_bytes: u16) -> Result<Self, AudioError> {
        if spec.sample_format != SampleFormat::Int {
            return Err(decode_err("expected integer PCM sample format"));
        }
        match (container_bytes, spec.bits_per_sample) {
            (1, 8) => biased_i8(r),
            (n, bits) => Err(decode_err(format!(
                "cannot read {bits}-bit sample (container {n} bytes) as i8"
            ))),
        }
    }
}

impl WavSample for i16 {
    fn write<W: Write>(self, w: &mut W, spec: &WavSpec) -> Result<(), AudioError> {
        match spec.bits_per_sample {
            16 => w.write_all(&self.to_le_bytes()).map_err(io_err),
            bits => Err(decode_err(format!(
                "cannot write i16 sample at {bits} bits"
            ))),
        }
    }

    fn read<R: Read>(r: &mut R, spec: &WavSpec, container_bytes: u16) -> Result<Self, AudioError> {
        if spec.sample_format != SampleFormat::Int {
            return Err(decode_err("expected integer PCM sample format"));
        }
        match (container_bytes, spec.bits_per_sample) {
            (1, 8) => Ok(biased_i8(r)? as i16),
            (2, 16) => Ok(i16::from_le_bytes(read_exact(r)?)),
            (n, bits) => Err(decode_err(format!(
                "cannot read {bits}-bit sample (container {n} bytes) as i16"
            ))),
        }
    }
}

impl WavSample for i32 {
    fn write<W: Write>(self, w: &mut W, spec: &WavSpec) -> Result<(), AudioError> {
        match spec.bits_per_sample {
            16 => w.write_all(&(self as i16).to_le_bytes()).map_err(io_err),
            24 => w.write_all(&self.to_le_bytes()[..3]).map_err(io_err),
            32 => w.write_all(&self.to_le_bytes()).map_err(io_err),
            bits => Err(decode_err(format!(
                "cannot write i32 sample at {bits} bits"
            ))),
        }
    }

    fn read<R: Read>(r: &mut R, spec: &WavSpec, container_bytes: u16) -> Result<Self, AudioError> {
        if spec.sample_format != SampleFormat::Int {
            return Err(decode_err("expected integer PCM sample format"));
        }
        match (container_bytes, spec.bits_per_sample) {
            (1, 8) => Ok(biased_i8(r)? as i32),
            (2, 16) => Ok(i16::from_le_bytes(read_exact(r)?) as i32),
            (3, 24) => Ok(sign_extend_i24(read_exact(r)?)),
            (4, 24) => {
                let bytes: [u8; 4] = read_exact(r)?;
                Ok(sign_extend_i24([bytes[0], bytes[1], bytes[2]]))
            }
            (4, 32) => Ok(i32::from_le_bytes(read_exact(r)?)),
            (n, bits) => Err(decode_err(format!(
                "cannot read {bits}-bit sample (container {n} bytes) as i32"
            ))),
        }
    }
}

impl WavSample for f32 {
    fn write<W: Write>(self, w: &mut W, spec: &WavSpec) -> Result<(), AudioError> {
        match spec.bits_per_sample {
            32 => w.write_all(&self.to_le_bytes()).map_err(io_err),
            bits => Err(decode_err(format!(
                "cannot write f32 sample at {bits} bits"
            ))),
        }
    }

    fn read<R: Read>(r: &mut R, spec: &WavSpec, container_bytes: u16) -> Result<Self, AudioError> {
        if spec.sample_format != SampleFormat::Float {
            return Err(decode_err("expected IEEE float sample format"));
        }
        match (container_bytes, spec.bits_per_sample) {
            (4, 32) => Ok(f32::from_le_bytes(read_exact(r)?)),
            (n, bits) => Err(decode_err(format!(
                "cannot read {bits}-bit sample (container {n} bytes) as f32"
            ))),
        }
    }
}

/// Largest `data` payload a classic RIFF/WAVE file can describe. The RIFF size
/// field is `36 + data bytes` and both sizes are `u32`, so anything larger
/// would be silently truncated in the header (RF64 is not implemented).
const MAX_DATA_BYTES: u64 = u32::MAX as u64 - 36;

/// The container a [`WavWriter`] produces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Container {
    /// Classic RIFF/WAVE. Limited to 4 GiB of audio data.
    #[default]
    Riff,
    /// RF64 (EBU Tech 3306): 64-bit sizes via a `ds64` chunk, for output
    /// larger than 4 GiB. Readers that only understand RIFF cannot open it.
    Rf64,
}

/// Picks the container for a payload of `data_bytes`: classic RIFF when it
/// fits, RF64 otherwise.
pub fn container_for_data_bytes(data_bytes: u64) -> Container {
    if data_bytes > MAX_DATA_BYTES {
        Container::Rf64
    } else {
        Container::Riff
    }
}

/// Writes WAV files sample-by-sample, patching the RIFF/data sizes on
/// [`WavWriter::finalize`].
///
/// With [`Container::Riff`], writes fail with [`AudioError::Unsupported`] once
/// the audio data would exceed the 4 GiB RIFF limit, rather than producing a
/// file whose header lies about its length. With [`Container::Rf64`] there is
/// no such limit.
pub struct WavWriter<W: Write + Seek> {
    writer: W,
    spec: WavSpec,
    container: Container,
    data_start: u64,
    bytes_written: u64,
}

impl WavWriter<BufWriter<File>> {
    /// Creates `path`, truncating it, and writes a placeholder RIFF header.
    pub fn create(path: impl AsRef<Path>, spec: WavSpec) -> Result<Self, AudioError> {
        Self::create_with_container(path, spec, Container::Riff)
    }

    /// Creates `path` with the given container.
    pub fn create_with_container(
        path: impl AsRef<Path>,
        spec: WavSpec,
        container: Container,
    ) -> Result<Self, AudioError> {
        let file = File::create(path).map_err(io_err)?;
        Self::new_with_container(BufWriter::new(file), spec, container)
    }
}

impl<W: Write + Seek> WavWriter<W> {
    /// Starts a classic RIFF file on `writer`.
    pub fn new(writer: W, spec: WavSpec) -> Result<Self, AudioError> {
        Self::new_with_container(writer, spec, Container::Riff)
    }

    /// Starts a file in `container` on `writer`.
    pub fn new_with_container(
        mut writer: W,
        spec: WavSpec,
        container: Container,
    ) -> Result<Self, AudioError> {
        let format_tag: u16 = match spec.sample_format {
            SampleFormat::Int => 1,
            SampleFormat::Float => 3,
        };
        let block_align = spec.channels * (spec.bits_per_sample / 8);
        let byte_rate = spec.sample_rate * block_align as u32;

        // RF64 uses 0xFFFFFFFF as "see ds64" for the RIFF and data sizes.
        let (riff_tag, riff_size_field): (&[u8; 4], u32) = match container {
            Container::Riff => (b"RIFF", 0),
            Container::Rf64 => (b"RF64", u32::MAX),
        };
        writer.write_all(riff_tag).map_err(io_err)?;
        writer
            .write_all(&riff_size_field.to_le_bytes())
            .map_err(io_err)?; // patched in finalize
        writer.write_all(b"WAVE").map_err(io_err)?;

        if container == Container::Rf64 {
            // ds64 payload: riffSize u64, dataSize u64, sampleCount u64, tableLength u32.
            writer.write_all(b"ds64").map_err(io_err)?;
            writer.write_all(&28u32.to_le_bytes()).map_err(io_err)?;
            writer.write_all(&[0u8; 28]).map_err(io_err)?; // patched in finalize
        }

        writer.write_all(b"fmt ").map_err(io_err)?;
        writer.write_all(&16u32.to_le_bytes()).map_err(io_err)?;
        writer
            .write_all(&format_tag.to_le_bytes())
            .map_err(io_err)?;
        writer
            .write_all(&spec.channels.to_le_bytes())
            .map_err(io_err)?;
        writer
            .write_all(&spec.sample_rate.to_le_bytes())
            .map_err(io_err)?;
        writer.write_all(&byte_rate.to_le_bytes()).map_err(io_err)?;
        writer
            .write_all(&block_align.to_le_bytes())
            .map_err(io_err)?;
        writer
            .write_all(&spec.bits_per_sample.to_le_bytes())
            .map_err(io_err)?;

        writer.write_all(b"data").map_err(io_err)?;
        let data_size_field = match container {
            Container::Riff => 0u32,
            Container::Rf64 => u32::MAX, // real size lives in ds64
        };
        writer
            .write_all(&data_size_field.to_le_bytes())
            .map_err(io_err)?; // patched in finalize

        let data_start = writer.stream_position().map_err(io_err)?;
        Ok(Self {
            writer,
            spec,
            container,
            data_start,
            bytes_written: 0,
        })
    }

    pub fn write_sample<S: WavSample>(&mut self, sample: S) -> Result<(), AudioError> {
        let sample_bytes = u64::from(self.spec.bits_per_sample / 8);
        let limit = match self.container {
            Container::Riff => MAX_DATA_BYTES,
            Container::Rf64 => u64::MAX,
        };
        if self.bytes_written.saturating_add(sample_bytes) > limit {
            return Err(AudioError::Unsupported(format!(
                "WAV data would exceed the 4 GiB RIFF limit ({MAX_DATA_BYTES} bytes); \
                 use Container::Rf64 for longer output"
            )));
        }
        sample.write(&mut self.writer, &self.spec)?;
        self.bytes_written += sample_bytes;
        Ok(())
    }

    /// RF64: writes the 64-bit sizes into the `ds64` chunk. The RIFF and data
    /// size fields keep their 0xFFFFFFFF placeholders.
    fn patch_rf64(&mut self) -> Result<(), AudioError> {
        let end = self.writer.seek(SeekFrom::End(0)).map_err(io_err)?;
        let riff_size = end.saturating_sub(8); // everything after "RF64" + its size field
        let block_align = u64::from(self.spec.channels) * u64::from(self.spec.bits_per_sample / 8);
        let sample_count = self.bytes_written / block_align.max(1);

        // ds64 payload starts at byte 20: riffSize, dataSize, sampleCount.
        self.writer.seek(SeekFrom::Start(20)).map_err(io_err)?;
        self.writer
            .write_all(&riff_size.to_le_bytes())
            .map_err(io_err)?;
        self.writer
            .write_all(&self.bytes_written.to_le_bytes())
            .map_err(io_err)?;
        self.writer
            .write_all(&sample_count.to_le_bytes())
            .map_err(io_err)?;
        self.writer.flush().map_err(io_err)
    }

    /// Patches the RIFF and `data` chunk sizes, flushes, and returns the
    /// underlying writer. An in-memory writer (`Cursor<Vec<u8>>`) yields its bytes this way.
    pub fn finalize(mut self) -> Result<W, AudioError> {
        self.writer.flush().map_err(io_err)?;
        if self.container == Container::Rf64 {
            self.patch_rf64()?;
            return Ok(self.writer);
        }
        // `write_sample` caps the payload, so these conversions cannot fail;
        // checked anyway so a future change cannot silently truncate a header.
        let data_size = u32::try_from(self.bytes_written)
            .map_err(|_| AudioError::Unsupported("WAV data exceeds RIFF size field".into()))?;
        let riff_size = u32::try_from(36 + self.bytes_written)
            .map_err(|_| AudioError::Unsupported("WAV data exceeds RIFF size field".into()))?;

        self.writer.seek(SeekFrom::Start(4)).map_err(io_err)?;
        self.writer
            .write_all(&riff_size.to_le_bytes())
            .map_err(io_err)?;

        self.writer
            .seek(SeekFrom::Start(self.data_start - 4))
            .map_err(io_err)?;
        self.writer
            .write_all(&data_size.to_le_bytes())
            .map_err(io_err)?;

        self.writer.flush().map_err(io_err)?;
        Ok(self.writer)
    }
}

/// Reads WAV files sample-by-sample via [`WavReader::samples`].
pub struct WavReader<R> {
    reader: R,
    spec: WavSpec,
    container_bytes: u16,
    samples_read: u64,
    total_samples: u64,
}

impl WavReader<BufReader<File>> {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, AudioError> {
        let file = File::open(path).map_err(io_err)?;
        Self::new(BufReader::new(file))
    }
}

impl<R: Read> WavReader<R> {
    pub fn new(mut reader: R) -> Result<Self, AudioError> {
        let tag: [u8; 4] = read_exact(&mut reader)?;
        if &tag != b"RIFF" && &tag != b"RF64" {
            return Err(decode_err("not a RIFF or RF64 file"));
        }
        let _riff_size = u32::from_le_bytes(read_exact(&mut reader)?);
        let wave: [u8; 4] = read_exact(&mut reader)?;
        if &wave != b"WAVE" {
            return Err(decode_err("RIFF file is not WAVE"));
        }

        let mut spec = None;
        let mut container_bytes = 0u16;
        // RF64 stores the real data size in `ds64`; the data chunk says 0xFFFFFFFF.
        let mut rf64_data_size: Option<u64> = None;

        loop {
            let id: [u8; 4] = read_exact(&mut reader)?;
            let size = u32::from_le_bytes(read_exact(&mut reader)?);
            match &id {
                b"fmt " => {
                    if size < 16 {
                        return Err(decode_err("fmt chunk shorter than 16 bytes"));
                    }
                    let format_tag = u16::from_le_bytes(read_exact(&mut reader)?);
                    let channels = u16::from_le_bytes(read_exact(&mut reader)?);
                    let sample_rate = u32::from_le_bytes(read_exact(&mut reader)?);
                    let _byte_rate = u32::from_le_bytes(read_exact(&mut reader)?);
                    let block_align = u16::from_le_bytes(read_exact(&mut reader)?);
                    let bits_per_sample = u16::from_le_bytes(read_exact(&mut reader)?);

                    // WAVE_FORMAT_EXTENSIBLE (0xFFFE, common in DAW output) keeps
                    // the real format in the SubFormat GUID; its first two bytes
                    // are the familiar format tag (1 = PCM, 3 = float).
                    let mut effective_tag = format_tag;
                    let mut consumed = 16u64;
                    if format_tag == 0xFFFE {
                        if size < 40 {
                            return Err(decode_err(
                                "WAVE_FORMAT_EXTENSIBLE fmt chunk shorter than 40 bytes",
                            ));
                        }
                        // cbSize (2), valid bits (2), channel mask (4), SubFormat (16).
                        let ext: [u8; 24] = read_exact(&mut reader)?;
                        effective_tag = u16::from_le_bytes([ext[8], ext[9]]);
                        consumed = 40;
                    }
                    skip(&mut reader, size as u64 - consumed)?;

                    if channels == 0 {
                        return Err(decode_err("WAV header declares 0 channels"));
                    }
                    let sample_format = match effective_tag {
                        1 => SampleFormat::Int,
                        3 => SampleFormat::Float,
                        other => {
                            return Err(decode_err(format!(
                                "unsupported WAV format tag {other} (only PCM and IEEE float)"
                            )))
                        }
                    };
                    container_bytes = block_align / channels;
                    spec = Some(WavSpec {
                        channels,
                        sample_rate,
                        bits_per_sample,
                        sample_format,
                    });
                }
                b"data" => {
                    let spec =
                        spec.ok_or_else(|| decode_err("WAV data chunk appeared before fmt chunk"))?;
                    if container_bytes == 0 {
                        return Err(decode_err("WAV header declares 0 block align"));
                    }
                    let data_bytes = if size == u32::MAX {
                        rf64_data_size
                            .ok_or_else(|| decode_err("RF64 data chunk without a ds64 chunk"))?
                    } else {
                        u64::from(size)
                    };
                    return Ok(Self {
                        reader,
                        spec,
                        container_bytes,
                        samples_read: 0,
                        total_samples: data_bytes / u64::from(container_bytes),
                    });
                }
                b"ds64" => {
                    if size < 28 {
                        return Err(decode_err("ds64 chunk shorter than 28 bytes"));
                    }
                    let _riff_size = u64::from_le_bytes(read_exact(&mut reader)?);
                    rf64_data_size = Some(u64::from_le_bytes(read_exact(&mut reader)?));
                    skip(&mut reader, u64::from(size) - 16)?;
                }
                _ => skip(&mut reader, u64::from(size))?,
            }
            if size % 2 == 1 {
                skip(&mut reader, 1)?; // RIFF chunks are word-aligned
            }
        }
    }

    pub fn spec(&self) -> WavSpec {
        self.spec
    }

    /// Duration in frames (independent of channel count).
    pub fn duration(&self) -> u64 {
        self.total_samples / u64::from(self.spec.channels)
    }

    pub fn samples<S: WavSample>(&mut self) -> WavSamples<'_, R, S> {
        WavSamples {
            reader: self,
            _marker: PhantomData,
        }
    }
}

fn skip<R: Read>(r: &mut R, n: u64) -> Result<(), AudioError> {
    std::io::copy(&mut r.by_ref().take(n), &mut std::io::sink())
        .map_err(io_err)
        .map(|_| ())
}

/// Streaming sample iterator returned by [`WavReader::samples`].
pub struct WavSamples<'r, R, S> {
    reader: &'r mut WavReader<R>,
    _marker: PhantomData<S>,
}

impl<'r, R: Read, S: WavSample> Iterator for WavSamples<'r, R, S> {
    type Item = Result<S, AudioError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.reader.samples_read >= self.reader.total_samples {
            return None;
        }
        self.reader.samples_read += 1;
        Some(S::read(
            &mut self.reader.reader,
            &self.reader.spec,
            self.reader.container_bytes,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_wave_format_extensible_pcm() {
        // A 16-bit mono WAV whose fmt chunk uses WAVE_FORMAT_EXTENSIBLE with the
        // PCM SubFormat GUID (the layout DAWs commonly write).
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&40u32.to_le_bytes());
        b.extend_from_slice(&0xFFFEu16.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&8_000u32.to_le_bytes());
        b.extend_from_slice(&16_000u32.to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(&22u16.to_le_bytes()); // cbSize
        b.extend_from_slice(&16u16.to_le_bytes()); // valid bits
        b.extend_from_slice(&4u32.to_le_bytes()); // channel mask
        b.extend_from_slice(&[
            1, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71,
        ]);
        b.extend_from_slice(b"data");
        b.extend_from_slice(&4u32.to_le_bytes());
        b.extend_from_slice(&1000i16.to_le_bytes());
        b.extend_from_slice(&(-1000i16).to_le_bytes());

        let mut reader = WavReader::new(std::io::Cursor::new(b)).unwrap();
        assert_eq!(reader.spec().sample_format, SampleFormat::Int);
        let got: Vec<i16> = reader.samples::<i16>().map(|s| s.unwrap()).collect();
        assert_eq!(got, vec![1000, -1000]);
    }

    fn round_trip_spec(spec: WavSpec, samples: &[i32]) -> Vec<i32> {
        let dir = std::env::temp_dir().join("tpt-av-audio-utils-wav-tests");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!(
            "roundtrip-{}-{:?}.wav",
            spec.bits_per_sample, spec.sample_format
        ));

        let mut writer = WavWriter::create(&path, spec).unwrap();
        for &s in samples {
            writer.write_sample(s).unwrap();
        }
        writer.finalize().unwrap();

        let mut reader = WavReader::open(&path).unwrap();
        assert_eq!(reader.spec(), spec);
        let out: Vec<i32> = reader.samples::<i32>().map(|s| s.unwrap()).collect();
        let _ = std::fs::remove_file(&path);
        out
    }

    #[test]
    fn refuses_to_write_past_riff_limit() {
        let spec = WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
        };
        let mut writer = WavWriter::new(std::io::Cursor::new(Vec::new()), spec).unwrap();
        // Fast-forward to two bytes short of the limit instead of writing 4 GiB.
        writer.bytes_written = MAX_DATA_BYTES - 2;
        writer.write_sample(1i16).unwrap();
        assert!(matches!(
            writer.write_sample(1i16),
            Err(AudioError::Unsupported(_))
        ));
        // The header can still be finalized at the exact limit.
        writer.finalize().unwrap();
    }

    #[test]
    fn container_switches_to_rf64_past_the_riff_limit() {
        assert_eq!(container_for_data_bytes(MAX_DATA_BYTES), Container::Riff);
        assert_eq!(
            container_for_data_bytes(MAX_DATA_BYTES + 1),
            Container::Rf64
        );
    }

    #[test]
    fn rf64_has_no_4gib_write_limit() {
        let spec = WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
        };
        let mut writer =
            WavWriter::new_with_container(std::io::Cursor::new(Vec::new()), spec, Container::Rf64)
                .unwrap();
        writer.bytes_written = MAX_DATA_BYTES + 10;
        writer.write_sample(1i16).unwrap();
        writer.finalize().unwrap();
    }

    #[test]
    fn rf64_round_trips_through_a_file() {
        let spec = WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
        };
        let path = std::env::temp_dir().join(format!(
            "tpt-av-audio-utils-rf64-{}.wav",
            std::process::id()
        ));
        let samples: Vec<i32> = (0..200).map(|i| i - 100).collect();

        let mut writer = WavWriter::create_with_container(&path, spec, Container::Rf64).unwrap();
        for &s in &samples {
            writer.write_sample(s as i16).unwrap();
        }
        writer.finalize().unwrap();

        // Header: RF64 tag, ds64 chunk, 64-bit data size = 200 samples * 2 bytes,
        // and sample count = frames per channel = 200 samples / 2 channels.
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[0..4], b"RF64");
        assert_eq!(&bytes[12..16], b"ds64");
        assert_eq!(
            u32::from_le_bytes(bytes[4..8].try_into().unwrap()),
            u32::MAX
        );
        assert_eq!(u64::from_le_bytes(bytes[28..36].try_into().unwrap()), 400);
        assert_eq!(u64::from_le_bytes(bytes[36..44].try_into().unwrap()), 100);

        let mut reader = WavReader::open(&path).unwrap();
        assert_eq!(reader.spec(), spec);
        assert_eq!(reader.duration(), 100);
        let out: Vec<i32> = reader.samples::<i32>().map(|s| s.unwrap()).collect();
        assert_eq!(out, samples);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn riff_limit_is_a_valid_u32_header_value() {
        assert_eq!(36 + MAX_DATA_BYTES, u32::MAX as u64);
    }

    #[test]
    fn round_trips_16_bit_pcm() {
        let spec = WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
        };
        let samples = vec![0, 16_000, -16_000, 32_767, -32_768];
        assert_eq!(round_trip_spec(spec, &samples), samples);
    }

    #[test]
    fn round_trips_24_bit_pcm() {
        let spec = WavSpec {
            channels: 1,
            sample_rate: 44_100,
            bits_per_sample: 24,
            sample_format: SampleFormat::Int,
        };
        let samples = vec![0, 8_388_607, -8_388_608, 1_234_567];
        assert_eq!(round_trip_spec(spec, &samples), samples);
    }

    #[test]
    fn round_trips_float32() {
        let spec = WavSpec {
            channels: 1,
            sample_rate: 44_100,
            bits_per_sample: 32,
            sample_format: SampleFormat::Float,
        };

        let dir = std::env::temp_dir().join("tpt-av-audio-utils-wav-tests");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("roundtrip-float.wav");

        let mut writer = WavWriter::create(&path, spec).unwrap();
        for v in [0.25f32, -0.5, 0.999] {
            writer.write_sample(v).unwrap();
        }
        writer.finalize().unwrap();

        let mut reader = WavReader::open(&path).unwrap();
        assert_eq!(reader.spec(), spec);
        let out: Vec<f32> = reader.samples::<f32>().map(|s| s.unwrap()).collect();
        assert_eq!(out, vec![0.25, -0.5, 0.999]);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn rejects_non_riff_data() {
        let result = WavReader::new(std::io::Cursor::new(b"not a wav".to_vec()));
        let err = match result {
            Ok(_) => panic!("expected an error for non-RIFF data"),
            Err(e) => e,
        };
        assert!(err.to_string().contains("RIFF"));
    }
}
