//! CLAP plugin hosting, via [`clack-host`](https://docs.rs/clack-host).
//!
//! This is the only module in this crate permitted to use `unsafe`. Loading
//! a third-party `.clap` dynamic library is inherently unsafe (as with any
//! `dlopen`: the library runs arbitrary code as soon as it is loaded), and
//! `clack-host`'s own bundle-loading entry point (`PluginEntry::load`) is
//! itself an `unsafe fn` for exactly that reason. Everything past that
//! loading boundary is `clack-host`'s own safe API.
//!
//! ## Scope
//!
//! - Audio-effect and instrument plugins, one audio port per side, with the
//!   channel count fixed at load time. Note input goes through
//!   [`HostedPlugin::note_on`] / [`HostedPlugin::note_off`].
//! - Parameter changes and notes are queued from the main thread and handed
//!   to the plugin sorted by frame offset. [`HostedPlugin::set_parameter_at`]
//!   gives sample-accurate placement within the next block.
//! - Plugin bundles are loaded from an explicit path. Use
//!   [`discovery`](crate::discovery) to find candidates in the standard
//!   CLAP directories.
//! - Dropping a [`ClapPluginNode`] stops and deactivates the plugin on the
//!   thread that drops it. Do not drop it on the audio thread.
//! - GUI hosting is not implemented.

#![allow(unsafe_code)]

use std::ffi::c_void;
use std::path::Path;
use std::ptr;
use std::sync::OnceLock;

use clack_extensions::params::{ParamInfoBuffer, PluginParams};
use clack_host::events::event_types::{NoteOffEvent, NoteOnEvent, ParamValueEvent};
use clack_host::events::Match;
use clack_host::prelude::*;
use tpt_av_audio_utils::{AudioBuffer, AudioError};

use crate::parameter::{ParameterId, ParameterInfo};
use crate::HostedPlugin;

/// Upper bound on events queued between two `process` calls. Events past
/// this are dropped (and counted) rather than allocating on the audio thread.
const EVENT_CAPACITY: usize = 1_024;

/// Most channels a node accepts. Per-block channel pointer arrays live on the
/// stack, so this bounds them without allocating on the audio thread.
const MAX_CHANNELS: usize = 32;

const CLAP_PROCESS_ERROR: i32 = 0;

/// `clap_audio_buffer_t` as the CLAP C header defines it.
///
/// The header makes `data32` and `data64` a union, so the struct is one pointer
/// wide. `clack-host` 0.2 (via `clap-sys` 0.5 and 0.6) declares them as two
/// fields, which moves `channel_count` to the wrong offset. A real plugin would
/// then see zero channels. This node therefore builds its own buffers and only
/// uses the 32-bit path. Those buffers reach the plugin through
/// [`RawProcess`]. Fixture: `tests/clap_fixture.rs`.
#[repr(C)]
struct RawAudioBuffer {
    data32: *mut *mut f32,
    channel_count: u32,
    latency: u32,
    constant_mask: u64,
}

/// `clap_process_t`, the same as `clap-sys`'s except that it uses
/// [`RawAudioBuffer`].
#[repr(C)]
struct RawProcess {
    steady_time: i64,
    frames_count: u32,
    transport: *const c_void,
    audio_inputs: *const RawAudioBuffer,
    audio_outputs: *mut RawAudioBuffer,
    audio_inputs_count: u32,
    audio_outputs_count: u32,
    in_events: *const c_void,
    out_events: *const c_void,
}

/// The plugin's `process` entry point, typed for [`RawProcess`]. Taken from the
/// plugin's `clap_plugin` struct and cast, which is ABI-compatible because
/// only the buffer struct differs.
type RawProcessFn = unsafe extern "C" fn(*const c_void, *const RawProcess) -> i32;

/// Minimal CLAP host callback set: only fetches the plugin's `params`
/// extension during initialization, and otherwise does nothing.
///
/// v1 does not react to the plugin's restart/process/callback requests —
/// the host (this engine) drives processing directly every block instead
/// of waiting to be woken up.
struct ClapHostShared {
    params: OnceLock<Option<PluginParams>>,
}

impl<'a> SharedHandler<'a> for ClapHostShared {
    fn initializing(&self, instance: InitializingPluginHandle<'a>) {
        let _ = self.params.set(instance.get_extension());
    }

    fn request_restart(&self) {}
    fn request_process(&self) {}
    fn request_callback(&self) {}
}

enum ClapHost {}

impl HostHandlers for ClapHost {
    type Shared<'a> = ClapHostShared;
    type MainThread<'a> = ();
    type AudioProcessor<'a> = ();
}

/// One queued plugin event. Stored by value so queueing never allocates on
/// the audio thread.
#[derive(Debug, Clone, Copy, PartialEq)]
enum QueuedEvent {
    Param {
        id: u32,
        value: f64,
    },
    NoteOn {
        channel: u16,
        key: u16,
        velocity: f64,
    },
    NoteOff {
        channel: u16,
        key: u16,
        velocity: f64,
    },
}

/// Events waiting for the next `process` call, kept sorted by frame offset
/// as CLAP requires. Insertion happens on the main thread; the audio thread
/// only reads the sorted list.
#[derive(Debug)]
struct EventQueue {
    entries: Vec<(u32, QueuedEvent)>,
    capacity: usize,
    dropped: usize,
}

impl EventQueue {
    fn with_capacity(capacity: usize) -> Self {
        Self {
            entries: Vec::with_capacity(capacity),
            capacity,
            dropped: 0,
        }
    }

    /// Queues `event` at `time` frames into the block. Stable: events with
    /// the same time keep their queueing order.
    fn push(&mut self, time: u32, event: QueuedEvent) {
        if self.entries.len() >= self.capacity {
            self.dropped += 1;
            return;
        }
        let at = self.entries.partition_point(|(t, _)| *t <= time);
        self.entries.insert(at, (time, event));
    }

    fn clear(&mut self) {
        self.entries.clear();
    }

    /// Writes the queued events, in time order, into a CLAP event buffer.
    /// Events with an invalid id (not representable by CLAP) are skipped.
    fn fill(&self, out: &mut EventBuffer) {
        for &(time, event) in &self.entries {
            match event {
                QueuedEvent::Param { id, value } => {
                    if let Some(clap_id) = ClapId::from_raw(id) {
                        out.push(&ParamValueEvent::new(
                            time,
                            clap_id,
                            Pckn::match_all(),
                            value,
                        ));
                    }
                }
                QueuedEvent::NoteOn {
                    channel,
                    key,
                    velocity,
                } => out.push(&NoteOnEvent::new(
                    time,
                    Pckn::new(0u16, channel, key, Match::All),
                    velocity,
                )),
                QueuedEvent::NoteOff {
                    channel,
                    key,
                    velocity,
                } => out.push(&NoteOffEvent::new(
                    time,
                    Pckn::new(0u16, channel, key, Match::All),
                    velocity,
                )),
            }
        }
    }
}

/// A loaded, activated CLAP plugin, adapted to [`HostedPlugin`].
pub struct ClapPluginNode {
    // Declared before `_entry` so the instance is torn down while the
    // library is still mapped. Field drop order is declaration order.
    instance: Option<PluginInstance<ClapHost>>,
    processor: Option<StartedPluginAudioProcessor<ClapHost>>,
    // Kept alive for as long as the instance needs the dynamic library mapped.
    _entry: PluginEntry,
    name: String,
    parameters: Vec<ParameterInfo>,
    channels: u16,
    max_block_frames: usize,
    /// The plugin's `clap_plugin`, as `*const c_void`. Valid while `instance` lives.
    plugin_ptr: *const c_void,
    /// The plugin's `process` entry point, cast to the header-correct type.
    process_fn: RawProcessFn,
    scratch_in: Vec<Vec<f32>>,
    scratch_out: Vec<Vec<f32>>,
    queue: EventQueue,
    input_events: EventBuffer,
    output_events: EventBuffer,
    steady_time: u64,
}

impl ClapPluginNode {
    /// Loads the first plugin exposed by the `.clap` bundle at `path`,
    /// activates it as a `channels`-channel plugin, and starts processing.
    ///
    /// # Safety-adjacent note
    ///
    /// Loading `path` executes the plugin's own initialization code. Only
    /// load plugins from a source you trust.
    pub fn load(
        path: &Path,
        sample_rate: f64,
        channels: u16,
        max_block_frames: usize,
    ) -> Result<Self, AudioError> {
        // SAFETY: loading a dynamic library is inherently unsafe (it may
        // run arbitrary code); the caller is trusted to only load plugins
        // from a known-good location, per this function's doc note.
        let entry = unsafe { PluginEntry::load(path) }
            .map_err(|e| AudioError::Backend(format!("clap: failed to load {path:?}: {e}")))?;

        let plugin_factory = entry
            .get_plugin_factory()
            .ok_or_else(|| AudioError::Backend(format!("clap: no plugin factory in {path:?}")))?;
        let descriptor = plugin_factory
            .plugin_descriptors()
            .next()
            .ok_or_else(|| AudioError::Backend(format!("clap: no plugins exposed by {path:?}")))?;
        let plugin_id = descriptor
            .id()
            .ok_or_else(|| AudioError::Backend(format!("clap: plugin in {path:?} has no id")))?;
        let name = descriptor
            .name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "clap plugin".to_string());

        let host_info = HostInfo::new(
            "TPT Audio",
            "TPT Solutions",
            "https://github.com/tpt-solutions/tpt-audio",
            env!("CARGO_PKG_VERSION"),
        )
        .map_err(|e| AudioError::Backend(format!("clap: invalid host info: {e}")))?;

        if channels as usize > MAX_CHANNELS {
            return Err(AudioError::InvalidConfig(format!(
                "clap: {channels} channels exceeds the {MAX_CHANNELS}-channel limit"
            )));
        }

        let mut instance = PluginInstance::<ClapHost>::new(
            |_| ClapHostShared {
                params: OnceLock::new(),
            },
            |_shared| (),
            &entry,
            plugin_id,
            &host_info,
        )
        .map_err(|e| AudioError::Backend(format!("clap: failed to instantiate: {e}")))?;

        let config = PluginAudioConfiguration {
            sample_rate,
            min_frames_count: 1,
            max_frames_count: max_block_frames as u32,
        };
        let stopped = instance
            .activate(|_, _| (), config)
            .map_err(|e| AudioError::Backend(format!("clap: failed to activate: {e}")))?;

        let parameters = Self::snapshot_parameters(&mut instance);

        // Take the raw plugin pointer and `process` entry point now. The
        // handle borrows `instance`, so it is dropped before `instance` moves.
        let (plugin_ptr, process_fn) = {
            let handle = instance.plugin_handle();
            let raw = handle.as_raw();
            let process = raw.process.ok_or_else(|| {
                AudioError::Backend(format!("clap: {path:?} exposes no process entry point"))
            })?;
            // SAFETY: both are `unsafe extern "C" fn` pointers that take a
            // `clap_plugin` pointer and a `clap_process` pointer and return an
            // `i32`-sized status. The only difference is the buffer struct
            // behind the second pointer, which `RawProcess` replaces.
            let process_fn: RawProcessFn = unsafe { std::mem::transmute(process) };
            (handle.as_raw_ptr() as *const c_void, process_fn)
        };

        let processor = stopped
            .start_processing()
            .map_err(|_| AudioError::Backend("clap: failed to start processing".to_string()))?;

        Ok(Self {
            instance: Some(instance),
            processor: Some(processor),
            _entry: entry,
            name,
            parameters,
            channels,
            max_block_frames,
            plugin_ptr,
            process_fn,
            scratch_in: vec![vec![0.0; max_block_frames]; channels as usize],
            scratch_out: vec![vec![0.0; max_block_frames]; channels as usize],
            queue: EventQueue::with_capacity(EVENT_CAPACITY),
            input_events: EventBuffer::with_capacity(EVENT_CAPACITY),
            output_events: EventBuffer::with_capacity(EVENT_CAPACITY),
            steady_time: 0,
        })
    }

    /// Number of events dropped because the queue was full since load.
    pub fn dropped_events(&self) -> usize {
        self.queue.dropped
    }

    /// Queries the plugin's `params` extension (if any) and returns its
    /// parameter surface. Must be called on the main thread before the
    /// audio processor is started.
    fn snapshot_parameters(instance: &mut PluginInstance<ClapHost>) -> Vec<ParameterInfo> {
        let params_ext = instance.access_shared_handler(|h| h.params.get().copied().flatten());
        let Some(params_ext) = params_ext else {
            return Vec::new();
        };

        let plugin_handle = instance.plugin_handle();
        let count = params_ext.count(&plugin_handle);
        let mut buffer = ParamInfoBuffer::new();
        let mut parameters = Vec::with_capacity(count as usize);
        for index in 0..count {
            if let Some(info) = params_ext.get_info(&plugin_handle, index, &mut buffer) {
                parameters.push(ParameterInfo::new(
                    ParameterId(info.id.get()),
                    String::from_utf8_lossy(info.name).into_owned(),
                    info.default_value as f32,
                    info.min_value as f32,
                    info.max_value as f32,
                ));
            }
        }
        parameters
    }

    /// Copies `buffer`'s interleaved channels into the pre-allocated
    /// per-channel scratch buffers. Allocation-free: `scratch` is sized to
    /// `max_block_frames` once at construction.
    fn deinterleave(buffer: &AudioBuffer, scratch: &mut [Vec<f32>], frames: usize) {
        let channels = buffer.channels as usize;
        for (c, channel_buf) in scratch.iter_mut().enumerate() {
            for (frame, sample) in channel_buf.iter_mut().take(frames).enumerate() {
                *sample = buffer.data[frame * channels + c];
            }
        }
    }

    /// Writes the per-channel scratch buffers back into `buffer`'s
    /// interleaved layout.
    fn interleave(buffer: &mut AudioBuffer, scratch: &[Vec<f32>], frames: usize) {
        let channels = buffer.channels as usize;
        for (c, channel_buf) in scratch.iter().enumerate() {
            for (frame, sample) in channel_buf.iter().take(frames).enumerate() {
                buffer.data[frame * channels + c] = *sample;
            }
        }
    }

    fn queue_time(&self, frame_offset: u32) -> u32 {
        let last = self.max_block_frames.saturating_sub(1) as u32;
        frame_offset.min(last)
    }
}

// SAFETY: the node is moved to the audio thread, so it must be `Send`. The
// only main-thread-bound piece is `instance`, which is touched solely in
// `Drop`; `processor` is the part used on the audio thread and is `Send` by
// clack's own contract. Callers must therefore drop a `ClapPluginNode` on the
// thread that loaded it (the main thread), never concurrently with processing.
// clack-host makes the same argument for `PluginInstanceInner`.
unsafe impl Send for ClapPluginNode {}

impl Drop for ClapPluginNode {
    fn drop(&mut self) {
        // Stop processing, then deactivate. `deactivate` needs the processor
        // handle back, which is why both halves are kept until now.
        if let (Some(processor), Some(instance)) = (self.processor.take(), self.instance.as_mut()) {
            instance.deactivate(processor.stop_processing());
        }
    }
}

impl HostedPlugin for ClapPluginNode {
    fn name(&self) -> &str {
        &self.name
    }

    fn parameters(&self) -> &[ParameterInfo] {
        &self.parameters
    }

    fn set_parameter(&mut self, id: ParameterId, value: f32) {
        self.set_parameter_at(id, value, 0);
    }

    fn set_parameter_at(&mut self, id: ParameterId, value: f32, frame_offset: u32) {
        let time = self.queue_time(frame_offset);
        self.queue.push(
            time,
            QueuedEvent::Param {
                id: id.0,
                value: f64::from(value),
            },
        );
    }

    fn note_on(&mut self, channel: u8, key: u8, velocity: f32) {
        self.queue.push(
            0,
            QueuedEvent::NoteOn {
                channel: u16::from(channel),
                key: u16::from(key),
                velocity: f64::from(velocity),
            },
        );
    }

    fn note_off(&mut self, channel: u8, key: u8, velocity: f32) {
        self.queue.push(
            0,
            QueuedEvent::NoteOff {
                channel: u16::from(channel),
                key: u16::from(key),
                velocity: f64::from(velocity),
            },
        );
    }

    fn process(&mut self, buffer: &mut AudioBuffer) -> Result<(), AudioError> {
        if buffer.channels != self.channels {
            return Err(AudioError::InvalidConfig(format!(
                "clap plugin '{}' expects {} channels, buffer has {}",
                self.name, self.channels, buffer.channels
            )));
        }
        let frames = buffer.frames.min(self.max_block_frames);

        Self::deinterleave(buffer, &mut self.scratch_in, frames);

        self.input_events.clear();
        self.queue.fill(&mut self.input_events);
        self.queue.clear();

        if self.processor.is_none() {
            return Err(AudioError::Backend(
                "clap: plugin already deactivated".into(),
            ));
        }

        // Channel pointers for this block, on the stack so nothing allocates.
        let mut in_ptrs = [ptr::null_mut::<f32>(); MAX_CHANNELS];
        let mut out_ptrs = [ptr::null_mut::<f32>(); MAX_CHANNELS];
        for c in 0..self.channels as usize {
            in_ptrs[c] = self.scratch_in[c].as_mut_ptr();
            out_ptrs[c] = self.scratch_out[c].as_mut_ptr();
        }
        let channel_count = u32::from(self.channels);
        let input = RawAudioBuffer {
            data32: in_ptrs.as_mut_ptr(),
            channel_count,
            latency: 0,
            constant_mask: 0,
        };
        let mut output = RawAudioBuffer {
            data32: out_ptrs.as_mut_ptr(),
            channel_count,
            latency: 0,
            constant_mask: 0,
        };

        let input_events = self.input_events.as_input();
        let mut output_events = self.output_events.as_output();
        let in_events = input_events.as_raw() as *const _ as *const c_void;
        let out_events = output_events.as_raw() as *const _ as *const c_void;

        let block = RawProcess {
            steady_time: self.steady_time as i64,
            frames_count: frames as u32,
            transport: ptr::null(),
            audio_inputs: &input,
            audio_outputs: &mut output,
            audio_inputs_count: 1,
            audio_outputs_count: 1,
            in_events,
            out_events,
        };
        // SAFETY: `plugin_ptr` is the live plugin, and the processor above keeps
        // it started. `block` and the buffers it points to outlive the call.
        let status = unsafe { (self.process_fn)(self.plugin_ptr, &block) };
        if status == CLAP_PROCESS_ERROR {
            return Err(AudioError::Backend(
                "clap: plugin reported an error from process".into(),
            ));
        }

        self.output_events.clear();
        self.steady_time = self.steady_time.wrapping_add(frames as u64);

        Self::interleave(buffer, &self.scratch_out, frames);

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deinterleave_interleave_round_trip() {
        // 2 channels, 3 frames: L0 R0 L1 R1 L2 R2.
        let mut buffer = AudioBuffer::new(3, 2);
        buffer
            .data
            .copy_from_slice(&[1.0, -1.0, 2.0, -2.0, 3.0, -3.0]);

        let mut scratch = vec![vec![0.0; 3]; 2];
        ClapPluginNode::deinterleave(&buffer, &mut scratch, 3);
        assert_eq!(scratch[0], [1.0, 2.0, 3.0]);
        assert_eq!(scratch[1], [-1.0, -2.0, -3.0]);

        // Simulate an effect that doubles the signal, then write it back.
        for channel in &mut scratch {
            for sample in channel.iter_mut() {
                *sample *= 2.0;
            }
        }

        let mut out = AudioBuffer::new(3, 2);
        ClapPluginNode::interleave(&mut out, &scratch, 3);
        assert_eq!(out.data, vec![2.0, -2.0, 4.0, -4.0, 6.0, -6.0]);
    }

    #[test]
    fn deinterleave_only_touches_requested_frames() {
        let mut buffer = AudioBuffer::new(4, 1);
        buffer.data.copy_from_slice(&[1.0, 2.0, 3.0, 4.0]);

        let mut scratch = vec![vec![9.0; 4]; 1];
        ClapPluginNode::deinterleave(&buffer, &mut scratch, 2);
        assert_eq!(scratch[0], [1.0, 2.0, 9.0, 9.0]);
    }

    fn note(key: u16) -> QueuedEvent {
        QueuedEvent::NoteOn {
            channel: 0,
            key,
            velocity: 1.0,
        }
    }

    #[test]
    fn queue_keeps_events_sorted_by_time_and_stable() {
        let mut q = EventQueue::with_capacity(8);
        q.push(10, note(1));
        q.push(2, note(2));
        q.push(10, note(3));
        q.push(5, note(4));
        let times: Vec<u32> = q.entries.iter().map(|(t, _)| *t).collect();
        assert_eq!(times, vec![2, 5, 10, 10]);
        // Equal times keep queueing order.
        assert_eq!(q.entries[2].1, note(1));
        assert_eq!(q.entries[3].1, note(3));
    }

    #[test]
    fn queue_drops_and_counts_past_capacity() {
        let mut q = EventQueue::with_capacity(2);
        q.push(0, note(1));
        q.push(0, note(2));
        q.push(0, note(3));
        assert_eq!(q.entries.len(), 2);
        assert_eq!(q.dropped, 1);
        q.clear();
        assert!(q.entries.is_empty());
    }
}
