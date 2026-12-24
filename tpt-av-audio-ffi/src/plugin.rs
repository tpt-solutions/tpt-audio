//! CLAP plugins: find bundles, load one, set parameters, send note events,
//! and process audio in place.
//!
//! A plugin handle is standalone. It is not inserted into an engine's timeline:
//! the engine renders clips, not plugin chains. Use the handle to process
//! blocks yourself, for example in an offline pass or in your own audio graph.
//!
//! Handles are not thread-safe. Use one plugin from one thread at a time.
//! `tpt_av_plugin_process` is allocation-free after load, so it can run on the
//! audio thread. Load, parameter edits, and note events are control-thread
//! calls unless the plugin documents otherwise.
//!
//! Loading a `.clap` bundle runs the plugin's own code. Load only plugins you
//! trust.

use std::ffi::{c_char, CString};
use std::path::{Path, PathBuf};

use tpt_av_audio::utils::AudioBuffer;
use tpt_av_audio_plugin::clap_host::ClapPluginNode;
use tpt_av_audio_plugin::discovery;
use tpt_av_audio_plugin::{HostedPlugin, ParameterId, ParameterInfo};

use crate::status::{
    check_out, fail, free_handle, guard, into_handle, invalid, null_arg, str_arg, Failure,
    TpAvStatus,
};

/// A list of plugin bundle paths found by `tpt_av_plugin_scan`. Release with
/// `tpt_av_plugin_list_free`.
pub enum TpAvPluginList {}

/// A loaded, activated plugin. Create with `tpt_av_plugin_load`, and release
/// with `tpt_av_plugin_free`.
pub enum TpAvPlugin {}

/// Describes one plugin parameter. `name` points into the plugin handle and is
/// valid until that handle is freed.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TpAvParameterInfo {
    /// Id to pass to `tpt_av_plugin_set_parameter`.
    pub id: u32,
    /// The plugin's default value.
    pub default_value: f32,
    /// Smallest accepted value.
    pub min: f32,
    /// Largest accepted value.
    pub max: f32,
    /// Display name, NUL-terminated.
    pub name: *const c_char,
}

struct PluginList {
    paths: Vec<CString>,
}

struct PluginState {
    node: ClapPluginNode,
    name: CString,
    parameters: Vec<ParameterInfo>,
    parameter_names: Vec<CString>,
    channels: u16,
    max_block_frames: usize,
    /// Allocated once at load, sized for the largest block, reused by `process`.
    scratch: AudioBuffer,
}

/// Converts a string to a C string, replacing any interior NUL so the
/// conversion never fails.
fn c_string(text: &str) -> CString {
    CString::new(text.replace('\0', " ")).unwrap_or_default()
}

/// Finds the parameter `id` and returns `value` clamped to its range.
fn clamped_for(parameters: &[ParameterInfo], id: u32, value: f32) -> Result<f32, Failure> {
    if !value.is_finite() {
        return Err(invalid("parameter value must be a finite number"));
    }
    parameters
        .iter()
        .find(|p| p.id == ParameterId(id))
        .map(|p| p.clamp(value))
        .ok_or_else(|| {
            fail(
                TpAvStatus::NotFound,
                format!("parameter {id} does not exist"),
            )
        })
}

/// Borrows a plugin handle mutably.
///
/// # Safety
///
/// `p` must be null or a live plugin handle, with no other live borrow.
unsafe fn plugin_mut<'a>(p: *mut TpAvPlugin) -> Result<&'a mut PluginState, Failure> {
    if p.is_null() {
        return Err(null_arg("plugin"));
    }
    // SAFETY: a non-null handle here is a `PluginState` from `into_handle`, and
    // the caller guarantees exclusive access.
    Ok(unsafe { &mut *p.cast::<PluginState>() })
}

/// Borrows a plugin list handle.
///
/// # Safety
///
/// `p` must be null or a live plugin list handle.
unsafe fn list_ref<'a>(p: *const TpAvPluginList) -> Result<&'a PluginList, Failure> {
    if p.is_null() {
        return Err(null_arg("list"));
    }
    // SAFETY: a non-null handle here is a `PluginList` from `into_handle`.
    Ok(unsafe { &*p.cast::<PluginList>() })
}

/// Searches the standard CLAP locations (and `CLAP_PATH`) for `.clap` bundles.
/// Writes a list handle to `out`. The list lists candidates only; nothing is
/// loaded. Release it with `tpt_av_plugin_list_free`.
///
/// # Safety
///
/// `out` must be writable.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_plugin_scan(out: *mut *mut TpAvPluginList) -> TpAvStatus {
    guard(|| {
        check_out(out, "out")?;
        let paths: Vec<PathBuf> = discovery::scan(&discovery::search_paths());
        let list = PluginList {
            paths: paths
                .iter()
                .map(|p| c_string(&p.to_string_lossy()))
                .collect(),
        };
        // SAFETY: `out` was checked for null.
        unsafe { out.write(into_handle(list).cast::<TpAvPluginList>()) };
        Ok(())
    })
}

/// Writes the number of bundles in the list.
///
/// # Safety
///
/// `list` must be a live list handle, and `out_len` writable.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_plugin_list_len(
    list: *const TpAvPluginList,
    out_len: *mut usize,
) -> TpAvStatus {
    guard(|| {
        check_out(out_len, "out_len")?;
        // SAFETY: forwarded from this function's contract.
        let list = unsafe { list_ref(list)? };
        // SAFETY: `out_len` was checked for null.
        unsafe { out_len.write(list.paths.len()) };
        Ok(())
    })
}

/// Writes the path of bundle `index` to `out`. The string is valid until the
/// list is freed. `index` must be less than the list length.
///
/// # Safety
///
/// `list` must be a live list handle, and `out` writable.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_plugin_list_path(
    list: *const TpAvPluginList,
    index: usize,
    out: *mut *const c_char,
) -> TpAvStatus {
    guard(|| {
        check_out(out, "out")?;
        // SAFETY: forwarded from this function's contract.
        let list = unsafe { list_ref(list)? };
        let path = list
            .paths
            .get(index)
            .ok_or_else(|| invalid(format!("index {index} is out of range")))?;
        // SAFETY: `out` was checked for null.
        unsafe { out.write(path.as_ptr()) };
        Ok(())
    })
}

/// Frees a list handle. Null is a no-op. Strings from it become invalid.
///
/// # Safety
///
/// `list` must be null or a handle that has not been freed.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_plugin_list_free(list: *mut TpAvPluginList) {
    // SAFETY: forwarded from this function's contract.
    unsafe { free_handle(list.cast::<PluginList>()) };
}

/// Loads the first plugin in the `.clap` bundle at `path` and activates it.
/// `channels` is the channel count it processes. `max_block_frames` is the
/// largest block that `tpt_av_plugin_process` accepts. Writes the handle to `out`.
///
/// # Safety
///
/// `path` must be a NUL-terminated UTF-8 path, and `out` writable.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_plugin_load(
    path: *const c_char,
    sample_rate: f64,
    channels: u16,
    max_block_frames: u32,
    out: *mut *mut TpAvPlugin,
) -> TpAvStatus {
    guard(|| {
        check_out(out, "out")?;
        // SAFETY: forwarded from this function's contract.
        let path = unsafe { str_arg(path, "path")? };
        if !(sample_rate.is_finite() && sample_rate > 0.0) {
            return Err(invalid("sample_rate must be a positive number"));
        }
        if channels == 0 {
            return Err(invalid("channels must be greater than 0"));
        }
        if max_block_frames == 0 {
            return Err(invalid("max_block_frames must be greater than 0"));
        }
        let max_block_frames = max_block_frames as usize;
        let node = ClapPluginNode::load(Path::new(path), sample_rate, channels, max_block_frames)?;

        let parameters = node.parameters().to_vec();
        let state = PluginState {
            name: c_string(node.name()),
            parameter_names: parameters.iter().map(|p| c_string(&p.name)).collect(),
            parameters,
            channels,
            max_block_frames,
            scratch: AudioBuffer::new(max_block_frames, channels),
            node,
        };
        // SAFETY: `out` was checked for null.
        unsafe { out.write(into_handle(state).cast::<TpAvPlugin>()) };
        Ok(())
    })
}

/// Frees a plugin handle and unloads the plugin. Null is a no-op.
///
/// # Safety
///
/// `plugin` must be null or a handle that has not been freed, and no other
/// thread may be inside a call on it.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_plugin_free(plugin: *mut TpAvPlugin) {
    // SAFETY: forwarded from this function's contract.
    unsafe { free_handle(plugin.cast::<PluginState>()) };
}

/// Writes the plugin's name to `out`. The string is valid until the plugin is freed.
///
/// # Safety
///
/// `plugin` must be a live handle, and `out` writable.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_plugin_name(
    plugin: *mut TpAvPlugin,
    out: *mut *const c_char,
) -> TpAvStatus {
    guard(|| {
        check_out(out, "out")?;
        // SAFETY: forwarded from this function's contract.
        let state = unsafe { plugin_mut(plugin)? };
        // SAFETY: `out` was checked for null.
        unsafe { out.write(state.name.as_ptr()) };
        Ok(())
    })
}

/// Writes how many parameters the plugin exposes.
///
/// # Safety
///
/// `plugin` must be a live handle, and `out` writable.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_plugin_parameter_count(
    plugin: *mut TpAvPlugin,
    out: *mut usize,
) -> TpAvStatus {
    guard(|| {
        check_out(out, "out")?;
        // SAFETY: forwarded from this function's contract.
        let state = unsafe { plugin_mut(plugin)? };
        // SAFETY: `out` was checked for null.
        unsafe { out.write(state.parameters.len()) };
        Ok(())
    })
}

/// Writes the description of parameter `index`. `index` must be less than the
/// parameter count.
///
/// # Safety
///
/// `plugin` must be a live handle, and `out` writable.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_plugin_parameter_info(
    plugin: *mut TpAvPlugin,
    index: usize,
    out: *mut TpAvParameterInfo,
) -> TpAvStatus {
    guard(|| {
        check_out(out, "out")?;
        // SAFETY: forwarded from this function's contract.
        let state = unsafe { plugin_mut(plugin)? };
        let info = state
            .parameters
            .get(index)
            .ok_or_else(|| invalid(format!("parameter index {index} is out of range")))?;
        let name = &state.parameter_names[index];
        let described = TpAvParameterInfo {
            id: info.id.0,
            default_value: info.default,
            min: info.min,
            max: info.max,
            name: name.as_ptr(),
        };
        // SAFETY: `out` was checked for null.
        unsafe { out.write(described) };
        Ok(())
    })
}

/// Sets parameter `id` to `value`, clamped to the parameter's range. An
/// unknown id is `NotFound`. Takes effect at the start of the next block.
///
/// # Safety
///
/// `plugin` must be a live handle, not in use by a process call.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_plugin_set_parameter(
    plugin: *mut TpAvPlugin,
    id: u32,
    value: f32,
) -> TpAvStatus {
    guard(|| {
        // SAFETY: forwarded from this function's contract.
        let state = unsafe { plugin_mut(plugin)? };
        let value = clamped_for(&state.parameters, id, value)?;
        state.node.set_parameter(ParameterId(id), value);
        Ok(())
    })
}

/// Like `tpt_av_plugin_set_parameter`, but the change takes effect `frame_offset`
/// frames into the next block, for sample-accurate automation. `frame_offset`
/// must be less than the plugin's `max_block_frames`.
///
/// # Safety
///
/// `plugin` must be a live handle, not in use by a process call.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_plugin_set_parameter_at(
    plugin: *mut TpAvPlugin,
    id: u32,
    value: f32,
    frame_offset: u32,
) -> TpAvStatus {
    guard(|| {
        // SAFETY: forwarded from this function's contract.
        let state = unsafe { plugin_mut(plugin)? };
        if frame_offset as usize >= state.max_block_frames {
            return Err(invalid(format!(
                "frame_offset {frame_offset} must be less than max_block_frames {}",
                state.max_block_frames
            )));
        }
        let value = clamped_for(&state.parameters, id, value)?;
        state
            .node
            .set_parameter_at(ParameterId(id), value, frame_offset);
        Ok(())
    })
}

/// Sends a note-on. Effect plugins ignore note events. `velocity` is
/// normalised to `0.0..=1.0`, and values outside that range are clamped.
///
/// # Safety
///
/// `plugin` must be a live handle, not in use by a process call.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_plugin_note_on(
    plugin: *mut TpAvPlugin,
    channel: u8,
    key: u8,
    velocity: f32,
) -> TpAvStatus {
    guard(|| {
        // SAFETY: forwarded from this function's contract.
        let state = unsafe { plugin_mut(plugin)? };
        if !velocity.is_finite() {
            return Err(invalid("velocity must be a finite number"));
        }
        state.node.note_on(channel, key, velocity.clamp(0.0, 1.0));
        Ok(())
    })
}

/// Sends a note-off. Effect plugins ignore note events. `velocity` is handled
/// as in `tpt_av_plugin_note_on`.
///
/// # Safety
///
/// `plugin` must be a live handle, not in use by a process call.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_plugin_note_off(
    plugin: *mut TpAvPlugin,
    channel: u8,
    key: u8,
    velocity: f32,
) -> TpAvStatus {
    guard(|| {
        // SAFETY: forwarded from this function's contract.
        let state = unsafe { plugin_mut(plugin)? };
        if !velocity.is_finite() {
            return Err(invalid("velocity must be a finite number"));
        }
        state.node.note_off(channel, key, velocity.clamp(0.0, 1.0));
        Ok(())
    })
}

/// Tells the plugin where the playhead is, in frames, so its automation
/// matches the timeline. Call once per block before `tpt_av_plugin_process`.
///
/// # Safety
///
/// `plugin` must be a live handle, not in use by a process call.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_plugin_set_playhead(
    plugin: *mut TpAvPlugin,
    frame: u64,
) -> TpAvStatus {
    guard(|| {
        // SAFETY: forwarded from this function's contract.
        let state = unsafe { plugin_mut(plugin)? };
        state.node.set_playhead(frame);
        Ok(())
    })
}

/// Processes one block in place. `samples` holds `frames * channels`
/// interleaved `f32` values, read as input and overwritten with output.
/// `frames` may be 0 (a no-op) and must not exceed `max_block_frames`.
///
/// Allocation-free after load, so it can run on the audio thread.
///
/// # Safety
///
/// `plugin` must be a live handle used by one thread at a time, and `samples`
/// must be readable and writable for `frames * channels` values.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_plugin_process(
    plugin: *mut TpAvPlugin,
    samples: *mut f32,
    frames: u32,
) -> TpAvStatus {
    guard(|| {
        // SAFETY: forwarded from this function's contract.
        let state = unsafe { plugin_mut(plugin)? };
        let frames = frames as usize;
        if frames > state.max_block_frames {
            return Err(invalid(format!(
                "frames {frames} exceeds max_block_frames {}",
                state.max_block_frames
            )));
        }
        if frames == 0 {
            return Ok(());
        }
        if samples.is_null() {
            return Err(null_arg("samples"));
        }
        let n = frames * usize::from(state.channels);
        // SAFETY: the caller guarantees `samples` holds `frames * channels` values.
        let block = unsafe { std::slice::from_raw_parts_mut(samples, n) };
        state.scratch.reset(frames, state.channels);
        state.scratch.data.copy_from_slice(block);
        state.node.process(&mut state.scratch)?;
        block.copy_from_slice(&state.scratch.data);
        Ok(())
    })
}

/// Writes how many events were dropped because the plugin's event queue was full.
///
/// # Safety
///
/// `plugin` must be a live handle, and `out` writable.
#[no_mangle]
pub unsafe extern "C" fn tpt_av_plugin_dropped_events(
    plugin: *mut TpAvPlugin,
    out: *mut usize,
) -> TpAvStatus {
    guard(|| {
        check_out(out, "out")?;
        // SAFETY: forwarded from this function's contract.
        let state = unsafe { plugin_mut(plugin)? };
        // SAFETY: `out` was checked for null.
        unsafe { out.write(state.node.dropped_events()) };
        Ok(())
    })
}
