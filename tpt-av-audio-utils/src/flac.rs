//! A dependency-free FLAC encoder.
//!
//! [`FlacWriter`] produces a native FLAC stream (`fLaC` marker, STREAMINFO,
//! then frames) for 16- and 24-bit integer PCM with 1–8 independent channels.
//! Frames use the fixed-blocksize strategy. Each subframe is the cheapest of:
//! constant, verbatim, or fixed-polynomial prediction of order 0–4 with a
//! single Rice partition.
//!
//! Deliberate limits:
//! - STREAMINFO's MD5 signature is left zeroed. The format treats zero as
//!   "not computed", and common decoders accept it.
//! - No stereo decorrelation, no LPC, and no partitioned Rice coding (partition
//!   order 0). Files are larger than libFLAC's default compression, but every
//!   frame is valid FLAC.
//!
//! Reference: <https://xiph.org/flac/format.html>

use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::Path;

use crate::error::AudioError;

/// Samples per channel in each full frame (FLAC's most common block size).
pub const DEFAULT_BLOCK_SIZE: u32 = 4096;

const MAX_BLOCK_SIZE: u32 = 65_535;
/// Frame numbers are written as at most six UTF-8-style bytes (31 bits).
const MAX_FRAME_NUMBER: u64 = (1 << 31) - 1;
/// STREAMINFO stores the total sample count in 36 bits.
const MAX_TOTAL_SAMPLES: u64 = (1 << 36) - 1;
const MAX_RICE_PARAMETER: u32 = 14;
const STREAMINFO_LEN: usize = 34;
/// Byte offset of STREAMINFO's body: `fLaC` plus the 4-byte block header.
const STREAMINFO_OFFSET: u64 = 8;

/// Subframe type codes (the 6-bit field after the zero padding bit).
const SUBFRAME_CONSTANT: u64 = 0;
const SUBFRAME_VERBATIM: u64 = 1;
const SUBFRAME_FIXED: u64 = 8;

/// Binomial coefficients of the fixed predictors, indexed by order. Residual
/// `r[t] = sum_j c[j] * x[t - j]`.
const FIXED_COEFFS: [&[i64]; 5] = [
    &[1],
    &[1, -1],
    &[1, -2, 1],
    &[1, -3, 3, -1],
    &[1, -4, 6, -4, 1],
];

/// The PCM layout of a FLAC stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlacSpec {
    /// Channel count, 1 to 8.
    pub channels: u16,
    /// Sample rate in Hz. Rates above 65535 Hz must be multiples of 10.
    pub sample_rate: u32,
    /// Sample width: 16 or 24.
    pub bits_per_sample: u16,
}

impl FlacSpec {
    fn validate(&self) -> Result<(), AudioError> {
        let invalid = |why: &str| AudioError::InvalidConfig(format!("FLAC: {why}"));
        if !(1..=8).contains(&self.channels) {
            return Err(invalid("channels must be 1..=8"));
        }
        if !matches!(self.bits_per_sample, 16 | 24) {
            return Err(invalid("bits_per_sample must be 16 or 24"));
        }
        if self.sample_rate == 0 || sample_rate_fields(self.sample_rate).is_none() {
            return Err(invalid(
                "sample rate is not representable in a FLAC frame header",
            ));
        }
        Ok(())
    }
}

/// Streaming FLAC encoder over any seekable writer.
///
/// Feed interleaved samples with [`write_sample`](Self::write_sample), then call
/// [`finalize`](Self::finalize). Finalizing is required: it patches the
/// STREAMINFO block with the final totals.
#[derive(Debug)]
pub struct FlacWriter<W: Write + Seek> {
    writer: W,
    spec: FlacSpec,
    block_size: u32,
    pending: Vec<i32>,
    frame_number: u64,
    total_samples: u64,
    min_block: u32,
    max_block: u32,
    min_frame: u32,
    max_frame: u32,
}

impl FlacWriter<BufWriter<File>> {
    /// Creates `path` and writes FLAC with the default block size.
    pub fn create(path: impl AsRef<Path>, spec: FlacSpec) -> Result<Self, AudioError> {
        let file = File::create(path).map_err(io_err)?;
        Self::new(BufWriter::new(file), spec)
    }
}

impl<W: Write + Seek> FlacWriter<W> {
    /// Starts a stream on `writer` with the default block size.
    pub fn new(writer: W, spec: FlacSpec) -> Result<Self, AudioError> {
        Self::with_block_size(writer, spec, DEFAULT_BLOCK_SIZE)
    }

    /// Starts a stream on `writer` with `block_size` samples per channel per
    /// frame (1 to 65535).
    pub fn with_block_size(
        mut writer: W,
        spec: FlacSpec,
        block_size: u32,
    ) -> Result<Self, AudioError> {
        spec.validate()?;
        if !(1..=MAX_BLOCK_SIZE).contains(&block_size) {
            return Err(AudioError::InvalidConfig(
                "FLAC block size must be 1..=65535".into(),
            ));
        }
        writer.write_all(b"fLaC").map_err(io_err)?;
        // Last-metadata-block flag set, block type 0 (STREAMINFO), 34-byte body.
        writer
            .write_all(&[0x80, 0, 0, STREAMINFO_LEN as u8])
            .map_err(io_err)?;
        // Placeholder body; finalize() overwrites it with the real totals.
        writer.write_all(&[0; STREAMINFO_LEN]).map_err(io_err)?;
        Ok(Self {
            writer,
            spec,
            block_size,
            pending: Vec::with_capacity(block_size as usize * usize::from(spec.channels)),
            frame_number: 0,
            total_samples: 0,
            min_block: u32::MAX,
            max_block: 0,
            min_frame: u32::MAX,
            max_frame: 0,
        })
    }

    /// Appends one interleaved sample. `sample` must fit the stream's bit depth
    /// (for 16-bit: `-32768..=32767`).
    pub fn write_sample(&mut self, sample: i32) -> Result<(), AudioError> {
        let half = 1i64 << (self.spec.bits_per_sample - 1);
        if !(-half..half).contains(&i64::from(sample)) {
            return Err(AudioError::InvalidConfig(format!(
                "FLAC sample {sample} is outside the {}-bit range",
                self.spec.bits_per_sample
            )));
        }
        self.pending.push(sample);
        if self.pending.len() == self.block_size as usize * usize::from(self.spec.channels) {
            self.flush_block()?;
        }
        Ok(())
    }

    /// Encodes any partial final frame, patches STREAMINFO, and flushes.
    /// Returns the underlying writer.
    pub fn finalize(mut self) -> Result<W, AudioError> {
        self.flush_block()?;
        let info = self.stream_info();
        self.writer
            .seek(SeekFrom::Start(STREAMINFO_OFFSET))
            .map_err(io_err)?;
        self.writer.write_all(&info).map_err(io_err)?;
        self.writer.flush().map_err(io_err)?;
        Ok(self.writer)
    }

    fn flush_block(&mut self) -> Result<(), AudioError> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let channels = usize::from(self.spec.channels);
        if self.pending.len() % channels != 0 {
            return Err(AudioError::InvalidConfig(
                "FLAC input ends in the middle of a frame".into(),
            ));
        }
        let frames = (self.pending.len() / channels) as u32;
        if self.frame_number > MAX_FRAME_NUMBER
            || self.total_samples + u64::from(frames) > MAX_TOTAL_SAMPLES
        {
            return Err(AudioError::Unsupported(
                "stream exceeds the FLAC length limit".into(),
            ));
        }
        let frame = encode_frame(&self.pending, self.spec, frames, self.frame_number);
        let len = u32::try_from(frame.len())
            .ok()
            .filter(|&len| len <= 0xFF_FFFF)
            .ok_or_else(|| AudioError::Unsupported("FLAC frame exceeds 16 MiB".into()))?;
        self.writer.write_all(&frame).map_err(io_err)?;

        self.total_samples += u64::from(frames);
        self.min_block = self.min_block.min(frames);
        self.max_block = self.max_block.max(frames);
        self.min_frame = self.min_frame.min(len);
        self.max_frame = self.max_frame.max(len);
        self.frame_number += 1;
        self.pending.clear();
        Ok(())
    }

    fn stream_info(&self) -> [u8; STREAMINFO_LEN] {
        let (min_block, max_block, min_frame, max_frame) = if self.frame_number == 0 {
            (self.block_size, self.block_size, 0, 0)
        } else {
            (
                self.min_block,
                self.max_block,
                self.min_frame,
                self.max_frame,
            )
        };
        let packed = (u64::from(self.spec.sample_rate) << 44)
            | (u64::from(self.spec.channels - 1) << 41)
            | (u64::from(self.spec.bits_per_sample - 1) << 36)
            | self.total_samples;
        let mut out = [0u8; STREAMINFO_LEN];
        out[0..2].copy_from_slice(&(min_block as u16).to_be_bytes());
        out[2..4].copy_from_slice(&(max_block as u16).to_be_bytes());
        out[4..7].copy_from_slice(&min_frame.to_be_bytes()[1..]);
        out[7..10].copy_from_slice(&max_frame.to_be_bytes()[1..]);
        out[10..18].copy_from_slice(&packed.to_be_bytes());
        // out[18..34]: MD5 signature, left zero (see module docs).
        out
    }
}

fn io_err(e: std::io::Error) -> AudioError {
    AudioError::Io(e)
}

/// Sample-rate header code and optional trailing field for `rate`.
/// `None` when the rate cannot be expressed.
fn sample_rate_fields(rate: u32) -> Option<(u8, Option<u16>)> {
    let code = match rate {
        88_200 => 0x1,
        176_400 => 0x2,
        192_000 => 0x3,
        8_000 => 0x4,
        16_000 => 0x5,
        22_050 => 0x6,
        24_000 => 0x7,
        32_000 => 0x8,
        44_100 => 0x9,
        48_000 => 0xA,
        96_000 => 0xB,
        _ => {
            return if let Ok(hz) = u16::try_from(rate) {
                Some((0xD, Some(hz)))
            } else if rate % 10 == 0 {
                u16::try_from(rate / 10).ok().map(|tens| (0xE, Some(tens)))
            } else {
                None
            };
        }
    };
    Some((code, None))
}

/// Block-size header code and optional trailing field (`frames - 1`).
fn block_size_code(frames: u32) -> (u8, Option<u16>) {
    if frames == 4096 {
        (0b1100, None)
    } else {
        // Code 0b0111: explicit 16-bit (block size - 1) after the header.
        (0b0111, Some((frames - 1) as u16))
    }
}

/// UTF-8-style encoding of a frame number (up to 31 bits, as FLAC specifies).
fn utf8_frame_number(value: u64) -> Vec<u8> {
    if value < 0x80 {
        return vec![value as u8];
    }
    // n-byte form carries 5n + 1 bits: 11, 16, 21, 26, 31 for n = 2..=6.
    let n = (2..=6).find(|&n| value < 1 << (5 * n + 1)).unwrap_or(6);
    let mut out = Vec::with_capacity(n);
    out.push(((0xFFu32 << (8 - n)) as u8) | (value >> (6 * (n - 1))) as u8);
    for i in (0..n - 1).rev() {
        out.push(0x80 | ((value >> (6 * i)) & 0x3F) as u8);
    }
    out
}

fn encode_frame(samples: &[i32], spec: FlacSpec, frames: u32, frame_number: u64) -> Vec<u8> {
    let channels = usize::from(spec.channels);
    let (bs_code, bs_ext) = block_size_code(frames);
    let (sr_code, sr_ext) =
        sample_rate_fields(spec.sample_rate).expect("sample rate was validated by FlacSpec");
    let bps_code: u8 = if spec.bits_per_sample == 16 {
        0b100
    } else {
        0b110
    };

    let mut header = vec![
        0xFF,
        0xF8, // sync 0x3FFE, reserved 0, fixed-blocksize strategy
        (bs_code << 4) | sr_code,
        (((spec.channels - 1) as u8) << 4) | (bps_code << 1),
    ];
    header.extend(utf8_frame_number(frame_number));
    if let Some(ext) = bs_ext {
        header.extend_from_slice(&ext.to_be_bytes());
    }
    if let Some(ext) = sr_ext {
        header.extend_from_slice(&ext.to_be_bytes());
    }
    header.push(crc8(&header));

    let mut body = BitWriter::default();
    for c in 0..channels {
        let lane: Vec<i32> = samples.iter().skip(c).step_by(channels).copied().collect();
        encode_subframe(&mut body, &lane, spec.bits_per_sample);
    }

    let mut frame = header;
    frame.extend(body.finish());
    let crc = crc16(&frame);
    frame.extend_from_slice(&crc.to_be_bytes());
    frame
}

fn encode_subframe(bw: &mut BitWriter, lane: &[i32], bps: u16) {
    let bps = u32::from(bps);
    let n = lane.len() as u64;
    if lane.iter().all(|&x| x == lane[0]) {
        subframe_header(bw, SUBFRAME_CONSTANT);
        bw.put(signed_bits(lane[0], bps), bps);
        return;
    }

    // Start from verbatim, then take any fixed order that is cheaper.
    let bps64 = u64::from(bps);
    let mut best_cost = 8 + n * bps64;
    let mut best: Option<(usize, u32)> = None;
    for order in 0..FIXED_COEFFS.len() {
        if order as u64 >= n {
            break;
        }
        let residuals = fixed_residuals(lane, order);
        let (k, rice_bits) = best_rice(&residuals);
        // Header (8) + warm-up samples + method (2) + partition order (4) + parameter (4).
        let cost = 8 + order as u64 * bps64 + 10 + rice_bits;
        if cost < best_cost {
            best_cost = cost;
            best = Some((order, k));
        }
    }

    match best {
        None => {
            subframe_header(bw, SUBFRAME_VERBATIM);
            for &x in lane {
                bw.put(signed_bits(x, bps), bps);
            }
        }
        Some((order, k)) => {
            subframe_header(bw, SUBFRAME_FIXED + order as u64);
            for &x in &lane[..order] {
                bw.put(signed_bits(x, bps), bps);
            }
            bw.put(0, 2); // residual coding method 0: 4-bit Rice parameter
            bw.put(0, 4); // partition order 0: a single partition
            bw.put(u64::from(k), 4);
            for r in fixed_residuals(lane, order) {
                rice_write(bw, zigzag(r), k);
            }
        }
    }
}

/// Subframe header: one zero padding bit, the 6-bit type, and a zero
/// wasted-bits flag.
fn subframe_header(bw: &mut BitWriter, ty: u64) {
    bw.put(ty << 1, 8);
}

fn fixed_residuals(lane: &[i32], order: usize) -> Vec<i32> {
    let coeffs = FIXED_COEFFS[order];
    (order..lane.len())
        .map(|t| {
            let sum: i64 = coeffs
                .iter()
                .enumerate()
                .map(|(j, &c)| c * i64::from(lane[t - j]))
                .sum();
            // Fits i32: |sum| <= 16 * 2^23 for 24-bit input at order 4.
            sum as i32
        })
        .collect()
}

fn zigzag(r: i32) -> u64 {
    u64::from(((r << 1) ^ (r >> 31)) as u32)
}

/// Cost in bits of Rice-coding `residuals` with parameter `k`.
fn rice_cost(residuals: &[i32], k: u32) -> u64 {
    let k = u64::from(k);
    residuals.iter().map(|&r| (zigzag(r) >> k) + 1 + k).sum()
}

/// The Rice parameter (0..=14) that codes `residuals` in the fewest bits,
/// and that cost. Only the parameters near the mean-based estimate are tried.
fn best_rice(residuals: &[i32]) -> (u32, u64) {
    let n = residuals.len().max(1) as u64;
    let mean = residuals.iter().map(|&r| zigzag(r)).sum::<u64>() / n;
    let centre = if mean == 0 {
        0
    } else {
        (63 - mean.leading_zeros()).min(MAX_RICE_PARAMETER)
    };
    let lo = centre.saturating_sub(1);
    let hi = (centre + 1).min(MAX_RICE_PARAMETER);
    (lo..=hi)
        .map(|k| (k, rice_cost(residuals, k)))
        .min_by_key(|&(_, bits)| bits)
        .expect("range is never empty")
}

fn rice_write(bw: &mut BitWriter, u: u64, k: u32) {
    let mut q = u >> k;
    while q >= 32 {
        bw.put(0, 32);
        q -= 32;
    }
    // q zeros followed by a one, as a single (q + 1)-bit value.
    bw.put(1, q as u32 + 1);
    bw.put(u & mask(k), k);
}

/// Low `bits` bits of `x` in two's complement.
fn signed_bits(x: i32, bits: u32) -> u64 {
    (x as u64) & mask(bits)
}

fn mask(n: u32) -> u64 {
    if n == 0 {
        0
    } else {
        (1u64 << n) - 1
    }
}

/// Most-significant-bit-first bit accumulator.
#[derive(Default)]
struct BitWriter {
    bytes: Vec<u8>,
    acc: u64,
    filled: u32,
}

impl BitWriter {
    /// Appends the low `n` bits of `value` (`n <= 32`).
    fn put(&mut self, value: u64, n: u32) {
        self.acc = (self.acc << n) | (value & mask(n));
        self.filled += n;
        while self.filled >= 8 {
            self.filled -= 8;
            self.bytes.push((self.acc >> self.filled) as u8);
        }
        self.acc &= mask(self.filled);
    }

    /// Pads the final byte with zero bits and returns the bytes.
    fn finish(mut self) -> Vec<u8> {
        if self.filled > 0 {
            self.bytes.push((self.acc << (8 - self.filled)) as u8);
        }
        self.bytes
    }
}

/// CRC-8 with polynomial x^8 + x^2 + x + 1 (0x07), as used by frame headers.
fn crc8(data: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &byte in data {
        crc ^= byte;
        for _ in 0..8 {
            crc = if crc & 0x80 != 0 {
                (crc << 1) ^ 0x07
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// CRC-16 with polynomial 0x8005, as used by frame footers.
fn crc16(data: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &byte in data {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x8005
            } else {
                crc << 1
            };
        }
    }
    crc
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn spec16(channels: u16) -> FlacSpec {
        FlacSpec {
            channels,
            sample_rate: 48_000,
            bits_per_sample: 16,
        }
    }

    fn encode(spec: FlacSpec, samples: &[i32], block: u32) -> Vec<u8> {
        let mut w = FlacWriter::with_block_size(Cursor::new(Vec::new()), spec, block).unwrap();
        for &s in samples {
            w.write_sample(s).unwrap();
        }
        w.finalize().unwrap().into_inner()
    }

    /// The frames the encoder should emit for `samples`, one `Vec` per frame.
    fn expected_frames(spec: FlacSpec, samples: &[i32], block: u32) -> Vec<Vec<u8>> {
        let per_frame = block as usize * usize::from(spec.channels);
        samples
            .chunks(per_frame)
            .enumerate()
            .map(|(i, chunk)| {
                let frames = (chunk.len() / usize::from(spec.channels)) as u32;
                encode_frame(chunk, spec, frames, i as u64)
            })
            .collect()
    }

    /// Checks one frame's sync, header CRC-8, and footer CRC-16. Returns the
    /// frame's block size in samples per channel.
    fn check_frame(frame: &[u8]) -> u32 {
        assert_eq!(&frame[0..2], &[0xFF, 0xF8], "frame sync");
        let mut p = 4;
        let first = frame[p];
        p += if first < 0x80 {
            1
        } else {
            first.leading_ones() as usize
        };
        let block = match frame[2] >> 4 {
            0b1100 => 4096,
            0b0111 => {
                let v = u32::from(u16::from_be_bytes([frame[p], frame[p + 1]])) + 1;
                p += 2;
                v
            }
            other => panic!("unexpected block code {other:#b}"),
        };
        match frame[2] & 0x0F {
            0xD | 0xE => p += 2,
            _ => {}
        }
        assert_eq!(crc8(&frame[..=p]), 0, "header CRC-8 must self-check");
        assert_eq!(crc16(frame), 0, "frame CRC-16 must self-check");
        block
    }

    #[test]
    fn crc_check_values_match_the_catalogue() {
        assert_eq!(crc8(b"123456789"), 0xF4);
        assert_eq!(crc16(b"123456789"), 0xFEE8);
    }

    #[test]
    fn utf8_frame_numbers_match_the_flac_spec() {
        assert_eq!(utf8_frame_number(0), vec![0x00]);
        assert_eq!(utf8_frame_number(0x7F), vec![0x7F]);
        assert_eq!(utf8_frame_number(0x80), vec![0xC2, 0x80]);
        assert_eq!(utf8_frame_number(0x7FF), vec![0xDF, 0xBF]);
        assert_eq!(utf8_frame_number(0x800), vec![0xE0, 0xA0, 0x80]);
        assert_eq!(utf8_frame_number(0x7FFF_FFFF).len(), 6);
    }

    #[test]
    fn bit_writer_packs_msb_first() {
        let mut bw = BitWriter::default();
        bw.put(0b101, 3);
        bw.put(0b11111, 5);
        bw.put(0b1, 1);
        assert_eq!(bw.finish(), vec![0b1011_1111, 0b1000_0000]);
    }

    #[test]
    fn stream_is_streaminfo_then_exactly_the_expected_frames() {
        // Two full 4096-frame blocks plus a 100-frame tail, mono ramp.
        let spec = spec16(1);
        let samples: Vec<i32> = (0..8_292).map(|i| (i % 2000) - 1000).collect();
        let bytes = encode(spec, &samples, 4096);

        assert_eq!(&bytes[0..4], b"fLaC");
        assert_eq!(bytes[4], 0x80, "STREAMINFO is the last metadata block");
        let packed = u64::from_be_bytes(bytes[18..26].try_into().unwrap());
        assert_eq!(packed & ((1 << 36) - 1), 8_292, "total samples");
        assert_eq!(u16::from_be_bytes([bytes[8], bytes[9]]), 100, "min block");
        assert_eq!(
            u16::from_be_bytes([bytes[10], bytes[11]]),
            4096,
            "max block"
        );

        let frames = expected_frames(spec, &samples, 4096);
        assert_eq!(frames.len(), 3);
        assert_eq!(bytes[42..], frames.concat()[..]);
        let blocks: Vec<u32> = frames.iter().map(|f| check_frame(f)).collect();
        assert_eq!(blocks, vec![4096, 4096, 100]);
    }

    #[test]
    fn frames_self_check_for_stereo_and_24_bit() {
        let spec = FlacSpec {
            channels: 2,
            sample_rate: 44_100,
            bits_per_sample: 24,
        };
        let mut samples = Vec::new();
        for i in 0..10_000i64 {
            samples.push(((i * 7919) % 8_388_608 - 4_194_304) as i32);
            samples.push(((i * i) % 3_000_000) as i32 - 1_500_000);
        }
        let bytes = encode(spec, &samples, 4096);
        let frames = expected_frames(spec, &samples, 4096);
        assert_eq!(bytes[42..], frames.concat()[..]);
        let total: u32 = frames.iter().map(|f| check_frame(f)).sum();
        assert_eq!(total, 10_000);
    }

    #[test]
    fn silence_uses_constant_subframes_and_stays_tiny() {
        let spec = spec16(2);
        let frame = &expected_frames(spec, &vec![0; 2 * 4096], 4096)[0];
        // Header (6 bytes incl. CRC-8) + two 1-byte constant subframes + CRC-16.
        assert!(frame.len() < 16, "silent frame took {} bytes", frame.len());
        check_frame(frame);
    }

    #[test]
    fn smooth_signal_compresses_below_verbatim() {
        let spec = spec16(1);
        let samples: Vec<i32> = (0..4096)
            .map(|i| (((i as f64) * 0.02).sin() * 20_000.0) as i32)
            .collect();
        let frame = &expected_frames(spec, &samples, 4096)[0];
        let verbatim_bytes = 4096 * 2;
        assert!(
            frame.len() < verbatim_bytes / 2,
            "encoded {} bytes for a verbatim size of {verbatim_bytes}",
            frame.len()
        );
        check_frame(frame);
    }

    #[test]
    fn rejects_out_of_range_samples_and_bad_specs() {
        let mut w = FlacWriter::new(Cursor::new(Vec::new()), spec16(1)).unwrap();
        assert!(w.write_sample(32_767).is_ok());
        assert!(w.write_sample(32_768).is_err());
        assert!(w.write_sample(-32_769).is_err());

        let bad = |spec: FlacSpec| FlacWriter::new(Cursor::new(Vec::new()), spec).is_err();
        assert!(bad(FlacSpec {
            channels: 0,
            ..spec16(1)
        }));
        assert!(bad(FlacSpec {
            channels: 9,
            ..spec16(1)
        }));
        assert!(bad(FlacSpec {
            bits_per_sample: 8,
            ..spec16(1)
        }));
        assert!(bad(FlacSpec {
            sample_rate: 0,
            ..spec16(1)
        }));
        assert!(bad(FlacSpec {
            sample_rate: 655_351,
            ..spec16(1)
        }));
        // Above 65535 Hz the rate must be a multiple of 10 (tens-of-Hz field).
        assert!(bad(FlacSpec {
            sample_rate: 65_537,
            ..spec16(1)
        }));
        assert!(!bad(FlacSpec {
            sample_rate: 65_540,
            ..spec16(1)
        }));
    }

    #[test]
    fn rejects_input_that_ends_mid_frame() {
        let mut w = FlacWriter::new(Cursor::new(Vec::new()), spec16(2)).unwrap();
        w.write_sample(1).unwrap();
        assert!(w.finalize().is_err());
    }

    #[test]
    fn empty_stream_is_just_the_header() {
        let bytes = encode(spec16(2), &[], 4096);
        assert_eq!(bytes.len(), 42);
        let packed = u64::from_be_bytes(bytes[18..26].try_into().unwrap());
        assert_eq!(packed & ((1 << 36) - 1), 0);
    }
}
