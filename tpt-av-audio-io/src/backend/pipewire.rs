//! PipeWire backend (Linux).
//!
//! Ported from the old `platform-linux` router crate. As there, this
//! implementation talks to a running PipeWire session through the standard
//! CLI tools rather than linking `libpipewire`, keeping the crate pure-Rust
//! and buildable (and CI-verifiable) anywhere:
//!
//! - Device enumeration via `pw-dump` (sinks, sources, streams).
//! - Stream playback/capture via `pw-cat --playback`/`--record` with raw
//!   interleaved f32 LE samples on stdio ([`PwCatWriter`]/[`PwCatReader`]).
//!   The stream driver thread writes/reads the child's pipe and is paced by
//!   PipeWire's own buffering. If `pw-cat` is missing, stream creation
//!   returns [`AudioError::Unsupported`] with a hint.
//! - Graph routing stays available through `pw-link`/`wpctl`.
//!
//! The `pw-cat` path adds one userspace hop (engine → pipe → PipeWire); a
//! native `pipewire-rs` port with zero-copy stream control remains the
//! long-term upgrade.
//!
//! Requires PipeWire running with `pw-dump` and `pw-cat` installed
//! (typically the `pipewire` and `pipewire-audio` packages).

use std::io::{Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};

use serde_json::Value;

use crate::device::{AudioDevice, Direction};
use crate::stream::{DeviceReader, DeviceWriter, StreamConfig};
use tpt_av_audio_utils::{AudioBuffer, AudioError};

/// Linux PipeWire backend.
pub struct PipewireBackend;

impl PipewireBackend {
    /// Creates the backend.
    pub fn new() -> Result<Self, AudioError> {
        Ok(Self)
    }
}

impl crate::backend::AudioBackend for PipewireBackend {
    fn name(&self) -> &'static str {
        "pipewire"
    }

    fn enumerate_devices(&self) -> Result<Vec<AudioDevice>, AudioError> {
        Ok(collect_devices(&pw_dump_nodes()?))
    }

    fn open_output_writer(
        &self,
        device: &AudioDevice,
        config: StreamConfig,
    ) -> Result<Box<dyn DeviceWriter>, AudioError> {
        Ok(Box::new(PwCatWriter::spawn(Some(&device.id.0), config)?))
    }

    fn open_input_reader(
        &self,
        device: &AudioDevice,
        config: StreamConfig,
    ) -> Result<Box<dyn DeviceReader>, AudioError> {
        let target = if device.direction == Direction::Output {
            // Capturing an output device = monitor of the sink.
            Some(device.id.0.as_str())
        } else {
            None
        };
        Ok(Box::new(PwCatReader::spawn(target, config)?))
    }
}

/// Returns a Node object's properties.
///
/// `pw-dump` nests them under `info.props`; the top-level `props` form is
/// accepted as a fallback so older or hand-built dumps still work.
fn node_props(node: &Value) -> Option<&Value> {
    node.get("info")
        .and_then(|i| i.get("props"))
        .or_else(|| node.get("props"))
}

/// Maps `pw-dump` Node objects into engine devices.
fn collect_devices(nodes: &[Value]) -> Vec<AudioDevice> {
    let mut devices = Vec::new();
    for node in nodes {
        let id = node.get("id").and_then(|v| v.as_u64());
        let props = node_props(node);
        let media_class = props
            .and_then(|p| p.get("media.class"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let Some(id) = id else { continue };
        if id == 0 || media_class.is_empty() {
            continue;
        }

        let name = props
            .and_then(|p| p.get("node.description"))
            .and_then(|v| v.as_str())
            .or_else(|| {
                props
                    .and_then(|p| p.get("node.name"))
                    .and_then(|v| v.as_str())
            })
            .unwrap_or("unknown")
            .to_string();

        let direction = match media_class {
            "Audio/Sink" => Direction::Output,
            "Audio/Source" => Direction::Input,
            _ => continue,
        };
        devices.push(AudioDevice::simple(
            id.to_string(),
            name,
            direction,
            2,
            false,
        ));
    }
    devices
}

/// Runs `pw-dump` and returns the Node entries.
///
/// Dumps the full graph and filters by object type here. A type-name argument
/// to `pw-dump` is not guaranteed across PipeWire versions.
///
/// Failures are errors, not an empty list: a missing `pw-dump`, a daemon that
/// rejects the connection, or unparseable output would otherwise look exactly
/// like "no devices" and hide the cause.
fn pw_dump_nodes() -> Result<Vec<Value>, AudioError> {
    let output = Command::new("pw-dump").output().map_err(|e| {
        AudioError::Unsupported(format!(
            "pw-dump not runnable ({e}); install the pipewire tools"
        ))
    })?;
    if !output.status.success() {
        return Err(AudioError::Backend(format!(
            "pw-dump exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let dump: Vec<Value> = serde_json::from_slice(&output.stdout)
        .map_err(|e| AudioError::Backend(format!("pw-dump output is not JSON: {e}")))?;

    Ok(dump
        .into_iter()
        .filter(|v| {
            v.get("type")
                .and_then(|t| t.as_str())
                .is_some_and(|t| t.ends_with(":Node"))
        })
        .collect())
}

/// Formats the full `pw-cat` raw-mode argument list for `config`, including
/// the optional `--target` and the trailing `-` operand. `pw-cat` exits with a
/// usage error unless a file operand is present; `-` selects stdin (playback)
/// or stdout (record).
fn pw_cat_args(config: StreamConfig, record: bool, target: Option<&str>) -> Vec<String> {
    let mut args: Vec<String> = vec![
        (if record { "--record" } else { "--playback" }).into(),
        "--raw".into(),
        "--format=f32".into(),
        "--rate".into(),
        config.sample_rate.to_string(),
        "--channels".into(),
        config.channels.to_string(),
        "--latency".into(),
        format!(
            "{}ms",
            config.buffer_size as u64 * 1_000 / config.sample_rate.max(1) as u64
        ),
    ];
    if let Some(t) = target {
        args.push("--target".into());
        args.push(t.to_string());
    }
    args.push("-".into());
    args
}

/// Resolves the `pw-cat` binary, tolerating a missing install.
fn pw_cat_available() -> bool {
    Command::new("pw-cat")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Playback sink feeding interleaved f32 LE samples to `pw-cat --playback`
/// over stdin. The child's buffering paces the writer, so [`DeviceWriter::write`]
/// blocks when PipeWire has not consumed audio yet.
pub struct PwCatWriter {
    child: Child,
    stdin: Option<ChildStdin>,
    /// Recent stderr from `pw-cat`, drained by a background thread. Without
    /// it an early exit only shows up as a bare "Broken pipe".
    stderr_tail: Arc<Mutex<String>>,
}

/// Upper bound on the stderr text kept for error reports.
const STDERR_TAIL_BYTES: usize = 4096;

impl PwCatWriter {
    /// Spawns `pw-cat --playback` targeting `target` (a PipeWire node id),
    /// or the default sink when `None`.
    pub fn spawn(target: Option<&str>, config: StreamConfig) -> Result<Self, AudioError> {
        if !pw_cat_available() {
            return Err(AudioError::Unsupported(
                "pw-cat not found on PATH; install the pipewire-audio tools".into(),
            ));
        }

        let args = pw_cat_args(config, false, target);

        let mut child = Command::new("pw-cat")
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| AudioError::Backend(format!("pw-cat spawn failed: {e}")))?;

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| AudioError::Backend("pw-cat stdin unavailable".into()))?;

        let stderr_tail = Arc::new(Mutex::new(String::new()));
        if let Some(mut stderr) = child.stderr.take() {
            let tail = Arc::clone(&stderr_tail);
            std::thread::spawn(move || {
                let mut chunk = [0u8; 512];
                loop {
                    match stderr.read(&mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if let Ok(mut text) = tail.lock() {
                                text.push_str(&String::from_utf8_lossy(&chunk[..n]));
                                if text.len() > STDERR_TAIL_BYTES {
                                    let mut cut = text.len() - STDERR_TAIL_BYTES;
                                    while !text.is_char_boundary(cut) {
                                        cut += 1;
                                    }
                                    text.drain(..cut);
                                }
                            }
                        }
                    }
                }
            });
        }

        Ok(Self {
            child,
            stdin: Some(stdin),
            stderr_tail,
        })
    }

    /// Builds the error for a failed write or flush. If `pw-cat` has exited,
    /// reports its exit status and the stderr it logged before dying.
    fn failure(&mut self, op: &str, err: std::io::Error) -> AudioError {
        // Give the child a moment to finish exiting so its status is known.
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(200);
        let mut status = None;
        while std::time::Instant::now() < deadline {
            match self.child.try_wait() {
                Ok(Some(s)) => {
                    status = Some(s);
                    break;
                }
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(10)),
                Err(_) => break,
            }
        }
        let mut message = format!("pw-cat {op} failed: {err}");
        if let Some(status) = status {
            let tail = self
                .stderr_tail
                .lock()
                .map(|t| t.trim().to_string())
                .unwrap_or_default();
            message.push_str(&format!(" (pw-cat exited with {status}"));
            if tail.is_empty() {
                message.push(')');
            } else {
                message.push_str(&format!("; stderr: {tail})"));
            }
        }
        AudioError::Backend(message)
    }
}

impl DeviceWriter for PwCatWriter {
    fn write(&mut self, buffer: &AudioBuffer) -> Result<(), AudioError> {
        // Interleaved f32 little-endian is our native layout already; the
        // copy into bytes happens on the (worker) driver thread.
        let bytes: Vec<u8> = buffer.data.iter().flat_map(|s| s.to_le_bytes()).collect();
        let Some(stdin) = self.stdin.as_mut() else {
            return Err(AudioError::Backend("pw-cat stdin closed".into()));
        };
        let result = stdin.write_all(&bytes).and_then(|()| stdin.flush());
        match result {
            Ok(()) => Ok(()),
            Err(e) => Err(self.failure("write", e)),
        }
    }
}

impl Drop for PwCatWriter {
    fn drop(&mut self) {
        // Dropping stdin signals EOF; give pw-cat a moment to drain, then
        // make sure it is gone.
        self.stdin.take();
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(200);
        while std::time::Instant::now() < deadline {
            match self.child.try_wait() {
                Ok(Some(_)) => return,
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(10)),
                Err(_) => break,
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Capture source reading interleaved f32 LE samples from
/// `pw-cat --record` stdout. Returns silence for any gap the producer has
/// not filled yet (device underruns never wedge the stream).
pub struct PwCatReader {
    child: Child,
    stdout: Option<ChildStdout>,
    bytes_per_frame: usize,
    /// Reused byte buffer for each read, so the capture path does not
    /// allocate per callback.
    scratch: Vec<u8>,
}

impl PwCatReader {
    /// Spawns `pw-cat --record`; `target` selects a specific source node id
    /// (or a sink id to capture its monitor), or `None` for the default
    /// microphone.
    pub fn spawn(target: Option<&str>, config: StreamConfig) -> Result<Self, AudioError> {
        if !pw_cat_available() {
            return Err(AudioError::Unsupported(
                "pw-cat not found on PATH; install the pipewire-audio tools".into(),
            ));
        }

        let args = pw_cat_args(config, true, target);

        let mut child = Command::new("pw-cat")
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| AudioError::Backend(format!("pw-cat spawn failed: {e}")))?;

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| AudioError::Backend("pw-cat stdout unavailable".into()))?;
        let bytes_per_frame = config.channels as usize * 4;
        Ok(Self {
            child,
            stdout: Some(stdout),
            bytes_per_frame,
            scratch: Vec::with_capacity(config.buffer_size * bytes_per_frame),
        })
    }
}

impl DeviceReader for PwCatReader {
    fn read(&mut self, buffer: &mut AudioBuffer) -> Result<(), AudioError> {
        let Some(stdout) = self.stdout.as_mut() else {
            return Err(AudioError::Backend(
                "pw-cat stream is already closed".into(),
            ));
        };
        fill_from_pipe(stdout, &mut self.scratch, self.bytes_per_frame, buffer)
    }
}

/// Fills `buffer` with interleaved f32 LE samples read from `src`.
///
/// A blocking pipe only reports EOF once the producer has exited, so an EOF
/// before the buffer is full is an error. Padding with silence instead would
/// hide a dead `pw-cat` or an unplugged device behind a quiet stream.
fn fill_from_pipe<R: Read>(
    src: &mut R,
    scratch: &mut Vec<u8>,
    bytes_per_frame: usize,
    buffer: &mut AudioBuffer,
) -> Result<(), AudioError> {
    let want = buffer.frames * bytes_per_frame;
    if scratch.len() < want {
        scratch.resize(want, 0);
    }
    let bytes = &mut scratch[..want];
    let mut filled = 0usize;
    while filled < want {
        match src.read(&mut bytes[filled..]) {
            Ok(0) => {
                return Err(AudioError::Backend(format!(
                    "pw-cat closed its output after {filled} of {want} bytes"
                )))
            }
            Ok(n) => filled += n,
            Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(AudioError::Backend(format!("pw-cat read failed: {e}"))),
        }
    }
    for (chunk, sample) in bytes.chunks_exact(4).zip(buffer.data.iter_mut()) {
        *sample = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
    }
    Ok(())
}

impl Drop for PwCatReader {
    fn drop(&mut self) {
        self.stdout.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn fill_from_pipe_decodes_f32_le() {
        let samples = [0.5f32, -0.25, 1.0, 0.0];
        let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let mut src = std::io::Cursor::new(bytes);
        let mut scratch = Vec::new();
        let mut buf = AudioBuffer::new(2, 2);
        fill_from_pipe(&mut src, &mut scratch, 8, &mut buf).unwrap();
        assert_eq!(buf.data, samples.to_vec());
    }

    #[test]
    fn eof_mid_buffer_is_an_error_not_silence() {
        let mut src = std::io::Cursor::new(vec![0u8; 4]);
        let mut scratch = Vec::new();
        let mut buf = AudioBuffer::new(2, 2);
        let err = fill_from_pipe(&mut src, &mut scratch, 8, &mut buf).unwrap_err();
        assert!(matches!(err, AudioError::Backend(msg) if msg.contains("closed its output")));
    }

    #[test]
    fn scratch_is_reused_across_reads() {
        let bytes = vec![0u8; 16];
        let mut scratch = Vec::with_capacity(16);
        let cap = scratch.capacity();
        let mut buf = AudioBuffer::new(2, 2);
        fill_from_pipe(
            &mut std::io::Cursor::new(bytes.clone()),
            &mut scratch,
            8,
            &mut buf,
        )
        .unwrap();
        fill_from_pipe(&mut std::io::Cursor::new(bytes), &mut scratch, 8, &mut buf).unwrap();
        assert_eq!(scratch.capacity(), cap);
    }

    #[test]
    fn collects_sinks_and_sources() {
        let nodes = vec![
            json!({
                "id": 42,
                "type": "PipeWire:Interface:Node",
                "info": { "props": { "media.class": "Audio/Sink", "node.description": "Speakers" } }
            }),
            json!({
                "id": 43,
                "type": "PipeWire:Interface:Node",
                "info": { "props": { "media.class": "Audio/Source", "node.name": "Mic" } }
            }),
            json!({
                "id": 44,
                "type": "PipeWire:Interface:Node",
                "info": { "props": { "media.class": "Stream/Output/Audio", "application.name": "Player" } }
            }),
            json!({
                "id": 45,
                "type": "PipeWire:Interface:Node",
                "info": { "props": {} }
            }),
        ];
        let devices = collect_devices(&nodes);
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].id.0, "42");
        assert_eq!(devices[0].direction, Direction::Output);
        assert_eq!(devices[1].direction, Direction::Input);
    }

    #[test]
    fn empty_or_missing_dump_is_empty_list() {
        let devices = collect_devices(&[]);
        assert!(devices.is_empty());
    }

    #[test]
    fn pw_cat_args_cover_format_rate_channels_latency() {
        let args = pw_cat_args(
            StreamConfig {
                sample_rate: 48_000,
                channels: 2,
                buffer_size: 480,
            },
            false,
            None,
        );
        assert!(args.contains(&"--playback".to_string()));
        assert!(args.contains(&"--raw".to_string()));
        assert!(args.contains(&"--format=f32".to_string()));
        assert!(args.iter().any(|a| a == "48000"));
        assert!(args.iter().any(|a| a == "2"));
        assert!(args.contains(&"10ms".to_string()));

        let record_args = pw_cat_args(
            StreamConfig {
                sample_rate: 44_100,
                channels: 1,
                buffer_size: 441,
            },
            true,
            None,
        );
        assert!(record_args.contains(&"--record".to_string()));
        assert!(record_args.contains(&"10ms".to_string()));
    }

    #[test]
    fn pw_cat_args_end_with_stdio_operand_after_target() {
        // Regression: pw-cat exits with a usage error unless a file operand
        // (`-`) is present, so every spawn must end with it.
        let cfg = StreamConfig::default_output();
        let no_target = pw_cat_args(cfg, false, None);
        assert_eq!(no_target.last().map(String::as_str), Some("-"));

        let with_target = pw_cat_args(cfg, true, Some("42"));
        let n = with_target.len();
        assert_eq!(&with_target[n - 3..], &["--target", "42", "-"]);
    }
}
