//! `tpt-av`: small command-line helpers built on the engine.
//!
//! ```text
//! tpt-av inspect <file>
//! tpt-av convert <input> <output.wav> [--format pcm16|pcm24|float32]
//! tpt-av validate <session.json>
//! tpt-av render <session.json> <output.wav> [--format pcm16|pcm24|float32]
//! ```
//!
//! Decoding uses the built-in decoders: WAV always, and AIFF/FLAC when the
//! `cadence` feature is enabled. No audio device is needed. Asset paths in a
//! session are resolved relative to the current directory.

use std::path::Path;
use std::process::ExitCode;

use tpt_av_audio::core_engine::decode::{decode_file, DecodeRegistry};
use tpt_av_audio::offline::render_session_to_wav_opts;
use tpt_av_audio::timeline::Session;
use tpt_av_audio::utils::wav::{container_for_data_bytes, SampleFormat, WavSpec, WavWriter};
use tpt_av_audio::WavExportFormat;

const USAGE: &str = "usage:
  tpt-av inspect <file>
  tpt-av convert <input> <output.wav> [--format pcm16|pcm24|float32]
  tpt-av validate <session.json>
  tpt-av render <session.json> <output.wav> [--format pcm16|pcm24|float32]";

enum CliError {
    /// Bad arguments: print the usage text and exit with status 2.
    Usage(String),
    /// The command was valid but failed: exit with status 1.
    Failed(String),
}

fn failed<E: std::fmt::Display>(e: E) -> CliError {
    CliError::Failed(e.to_string())
}

fn usage(msg: impl Into<String>) -> CliError {
    CliError::Usage(msg.into())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("inspect") => match args.as_slice() {
            [_, file] => inspect(Path::new(file)),
            _ => Err(usage("inspect takes exactly one file")),
        },
        Some("convert") => convert(&args[1..]),
        Some("validate") => match args.as_slice() {
            [_, file] => validate(Path::new(file)),
            _ => Err(usage("validate takes exactly one session file")),
        },
        Some("render") => render(&args[1..]),
        _ => Err(usage("unknown or missing command")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(CliError::Usage(msg)) => {
            eprintln!("{msg}\n\n{USAGE}");
            ExitCode::from(2)
        }
        Err(CliError::Failed(msg)) => {
            eprintln!("error: {msg}");
            ExitCode::FAILURE
        }
    }
}

fn inspect(path: &Path) -> Result<(), CliError> {
    let decoded = decode_file(&DecodeRegistry::with_builtins(), path).map_err(failed)?;
    let frames = decoded.frames();
    let peak = decoded.data.iter().fold(0.0f32, |p, &s| p.max(s.abs()));
    let mean_square: f64 = if decoded.data.is_empty() {
        0.0
    } else {
        decoded
            .data
            .iter()
            .map(|&s| f64::from(s) * f64::from(s))
            .sum::<f64>()
            / decoded.data.len() as f64
    };
    let rms = mean_square.sqrt() as f32;

    println!("file:        {}", path.display());
    println!("sample rate: {} Hz", decoded.sample_rate);
    println!("channels:    {}", decoded.channels);
    println!("frames:      {frames}");
    println!(
        "duration:    {:.3} s",
        frames as f64 / f64::from(decoded.sample_rate.max(1))
    );
    println!("peak:        {}", dbfs(peak));
    println!("rms:         {}", dbfs(rms));
    Ok(())
}

fn dbfs(x: f32) -> String {
    if x <= 0.0 {
        "-inf dBFS".to_string()
    } else {
        format!("{:.1} dBFS", 20.0 * x.log10())
    }
}

/// Splits `args` into positionals and an optional `--format` flag.
fn parse_format_flag(args: &[String]) -> Result<(Vec<&str>, WavExportFormat), CliError> {
    let mut format = WavExportFormat::Pcm16;
    let mut positional: Vec<&str> = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--format" {
            let value = iter.next().ok_or_else(|| usage("--format needs a value"))?;
            format = match value.as_str() {
                "pcm16" => WavExportFormat::Pcm16,
                "pcm24" => WavExportFormat::Pcm24,
                "float32" => WavExportFormat::Float32,
                other => return Err(usage(format!("unknown format '{other}'"))),
            };
        } else {
            positional.push(arg);
        }
    }
    Ok((positional, format))
}

fn render(args: &[String]) -> Result<(), CliError> {
    let (positional, format) = parse_format_flag(args)?;
    let (input, output) = match positional.as_slice() {
        [input, output] => (*input, *output),
        _ => return Err(usage("render needs a <session.json> and an <output.wav>")),
    };
    let session = Session::load(input).map_err(failed)?;
    render_session_to_wav_opts(&session, output, format).map_err(failed)?;
    println!(
        "rendered {output}: {:.3} s, {} Hz, 2 ch, {format:?}",
        session.duration_frames() as f64 / f64::from(session.sample_rate.max(1)),
        session.sample_rate
    );
    Ok(())
}

fn is_synthetic(path: &Path) -> bool {
    path.to_string_lossy().contains("://")
}

/// Checks a session file without rendering it. Errors would make `render`
/// fail; warnings describe clips that play past the end of their source.
fn validate(path: &Path) -> Result<(), CliError> {
    let session = Session::load(path).map_err(failed)?;
    let mut errors: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut clips = 0usize;

    for track in &session.tracks {
        for clip in &track.clips {
            clips += 1;
            let Some(asset) = session.asset(clip.asset_id) else {
                errors.push(format!(
                    "track '{}': clip {} uses unknown asset {}",
                    track.name, clip.id.0, clip.asset_id.0
                ));
                continue;
            };
            if !is_synthetic(&asset.file_path) && !asset.file_path.exists() {
                errors.push(format!(
                    "asset {} file not found: {}",
                    asset.id.0,
                    asset.file_path.display()
                ));
            }
            if clip.source_offset + clip.duration_frames > asset.duration_frames {
                warnings.push(format!(
                    "track '{}': clip {} reads past the end of asset {} ({} > {} frames)",
                    track.name,
                    clip.id.0,
                    asset.id.0,
                    clip.source_offset + clip.duration_frames,
                    asset.duration_frames
                ));
            }
        }
    }

    println!("session:  {}", session.name);
    println!("rate:     {} Hz", session.sample_rate);
    println!("tracks:   {}", session.tracks.len());
    println!("clips:    {clips}");
    println!("assets:   {}", session.assets.len());
    for w in &warnings {
        println!("warning:  {w}");
    }
    for e in &errors {
        println!("error:    {e}");
    }
    if errors.is_empty() {
        println!("result:   ok ({} warning(s))", warnings.len());
        Ok(())
    } else {
        Err(CliError::Failed(format!(
            "{} error(s) found; render would fail",
            errors.len()
        )))
    }
}

fn convert(args: &[String]) -> Result<(), CliError> {
    let (positional, format) = parse_format_flag(args)?;
    let (input, output) = match positional.as_slice() {
        [input, output] => (*input, *output),
        _ => return Err(usage("convert needs an <input> and an <output.wav>")),
    };

    let decoded =
        decode_file(&DecodeRegistry::with_builtins(), Path::new(input)).map_err(failed)?;
    let (bits_per_sample, sample_format) = match format {
        WavExportFormat::Pcm16 => (16, SampleFormat::Int),
        WavExportFormat::Pcm24 => (24, SampleFormat::Int),
        WavExportFormat::Float32 => (32, SampleFormat::Float),
    };
    let spec = WavSpec {
        channels: decoded.channels,
        sample_rate: decoded.sample_rate,
        bits_per_sample,
        sample_format,
    };

    let bytes_per_sample = u64::from(spec.bits_per_sample / 8);
    let data_bytes = decoded.data.len() as u64 * bytes_per_sample;
    let mut writer =
        WavWriter::create_with_container(output, spec, container_for_data_bytes(data_bytes))
            .map_err(failed)?;
    for &sample in &decoded.data {
        let s = sample.clamp(-1.0, 1.0);
        match format {
            WavExportFormat::Pcm16 => writer.write_sample((s * 32_767.0) as i16),
            WavExportFormat::Pcm24 => writer.write_sample((s * 8_388_607.0) as i32),
            WavExportFormat::Float32 => writer.write_sample(s),
        }
        .map_err(failed)?;
    }
    writer.finalize().map_err(failed)?;

    println!(
        "wrote {output}: {} frames, {} Hz, {} ch, {format:?}",
        decoded.frames(),
        decoded.sample_rate,
        decoded.channels
    );
    Ok(())
}
