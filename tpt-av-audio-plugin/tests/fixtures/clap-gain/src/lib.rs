//! A minimal CLAP audio-effect plugin for testing `tpt-av-audio-plugin`'s host
//! against a real `.clap` binary.
//!
//! It multiplies every sample by a gain that starts at [`DEFAULT_GAIN`]. The
//! gain is exposed as one automatable parameter, `"Gain"`, with id 0. Events
//! change the gain sample-accurately:
//!
//! - a `clap.param_value` event for id 0 sets the gain to its value;
//! - a note-on event sets the gain to the note's velocity. This is a test
//!   hook, not an instrument behaviour, so the host can observe note delivery.
//!
//! Test-only and never published. The structs below mirror the CLAP C ABI
//! (version 1.2) for the subset used here. Field order and types must match
//! `clap/*.h` exactly.

#![allow(clippy::missing_safety_doc)]

use std::ffi::{c_char, c_void, CStr};
use std::ptr;

/// Gain before any event changes it.
pub const DEFAULT_GAIN: f32 = 0.5;

const CLAP_PROCESS_CONTINUE: i32 = 1;
const PLUGIN_ID: &[u8] = b"tpt.test.gain";
const FACTORY_ID: &[u8] = b"clap.plugin-factory";
const AUDIO_PORTS_ID: &[u8] = b"clap.audio-ports";
const PARAMS_ID: &[u8] = b"clap.params";
const CLAP_INVALID_ID: u32 = u32::MAX;
const CLAP_AUDIO_PORT_IS_MAIN: u32 = 1 << 0;
const CLAP_PARAM_IS_AUTOMATABLE: u32 = 1 << 0;
const PARAM_ID_GAIN: u32 = 0;

/// `CLAP_CORE_EVENT_SPACE_ID`: the only event space this plugin reads.
const CORE_EVENT_SPACE_ID: u16 = 0;
const EVENT_NOTE_ON: u16 = 0;
const EVENT_PARAM_VALUE: u16 = 5;

#[repr(C)]
pub struct ClapVersion {
    major: u32,
    minor: u32,
    revision: u32,
}

const CLAP_VERSION: ClapVersion = ClapVersion {
    major: 1,
    minor: 2,
    revision: 0,
};

#[repr(C)]
pub struct ClapPluginDescriptor {
    clap_version: ClapVersion,
    id: *const c_char,
    name: *const c_char,
    vendor: *const c_char,
    url: *const c_char,
    manual_url: *const c_char,
    support_url: *const c_char,
    version: *const c_char,
    description: *const c_char,
    features: *const *const c_char,
}

#[repr(C)]
pub struct ClapPlugin {
    desc: *const ClapPluginDescriptor,
    plugin_data: *mut c_void,
    init: unsafe extern "C" fn(*const ClapPlugin) -> bool,
    destroy: unsafe extern "C" fn(*const ClapPlugin),
    activate: unsafe extern "C" fn(*const ClapPlugin, f64, u32, u32) -> bool,
    deactivate: unsafe extern "C" fn(*const ClapPlugin),
    start_processing: unsafe extern "C" fn(*const ClapPlugin) -> bool,
    stop_processing: unsafe extern "C" fn(*const ClapPlugin),
    reset: unsafe extern "C" fn(*const ClapPlugin),
    process: unsafe extern "C" fn(*const ClapPlugin, *const ClapProcess) -> i32,
    get_extension: unsafe extern "C" fn(*const ClapPlugin, *const c_char) -> *const c_void,
    on_main_thread: unsafe extern "C" fn(*const ClapPlugin),
}

#[repr(C)]
pub struct ClapAudioBuffer {
    // The CLAP header makes `data32` and `data64` a union, so the struct is
    // one pointer wide. clap-sys 0.5/0.6 declare two fields instead; the
    // tpt-av-audio-plugin host works around that with its own struct.
    data32: *mut *mut f32,
    channel_count: u32,
    latency: u32,
    constant_mask: u64,
}

#[repr(C)]
pub struct ClapProcess {
    steady_time: i64,
    frames_count: u32,
    transport: *const c_void,
    audio_inputs: *const ClapAudioBuffer,
    audio_outputs: *mut ClapAudioBuffer,
    audio_inputs_count: u32,
    audio_outputs_count: u32,
    in_events: *const ClapInputEvents,
    out_events: *const c_void,
}

/// `clap_input_events_t`: a read-only, indexed list of events for one block.
#[repr(C)]
pub struct ClapInputEvents {
    ctx: *mut c_void,
    size: unsafe extern "C" fn(*const ClapInputEvents) -> u32,
    get: unsafe extern "C" fn(*const ClapInputEvents, u32) -> *const ClapEventHeader,
}

/// `clap_event_header_t`. Every event starts with this header.
#[repr(C)]
pub struct ClapEventHeader {
    size: u32,
    time: u32,
    space_id: u16,
    kind: u16,
    flags: u32,
}

#[repr(C)]
pub struct ClapPluginFactory {
    get_plugin_count: unsafe extern "C" fn(*const ClapPluginFactory) -> u32,
    get_plugin_descriptor:
        unsafe extern "C" fn(*const ClapPluginFactory, u32) -> *const ClapPluginDescriptor,
    create_plugin: unsafe extern "C" fn(
        *const ClapPluginFactory,
        *const c_void,
        *const c_char,
    ) -> *const ClapPlugin,
}

#[repr(C)]
pub struct ClapPluginEntry {
    clap_version: ClapVersion,
    init: unsafe extern "C" fn(*const c_char) -> bool,
    deinit: unsafe extern "C" fn(),
    get_factory: unsafe extern "C" fn(*const c_char) -> *const c_void,
}

/// `clap_plugin_audio_ports_t`: one main stereo input and one main stereo output.
#[repr(C)]
pub struct ClapPluginAudioPorts {
    count: unsafe extern "C" fn(*const ClapPlugin, bool) -> u32,
    get: unsafe extern "C" fn(*const ClapPlugin, u32, bool, *mut ClapAudioPortInfo),
}

/// `clap_audio_port_info_t`.
#[repr(C)]
pub struct ClapAudioPortInfo {
    id: u32,
    name: [c_char; 256],
    flags: u32,
    channel_count: u32,
    port_type: *const c_char,
    in_place_pair: u32,
}

/// `clap_plugin_params_t`: the `clap.params` extension.
#[repr(C)]
pub struct ClapPluginParams {
    count: unsafe extern "C" fn(*const ClapPlugin) -> u32,
    get_info: unsafe extern "C" fn(*const ClapPlugin, u32, *mut ClapParamInfo) -> bool,
    get_value: unsafe extern "C" fn(*const ClapPlugin, u32, *mut f64) -> bool,
    value_to_text: unsafe extern "C" fn(*const ClapPlugin, u32, f64, *mut c_char, u32) -> bool,
    text_to_value: unsafe extern "C" fn(*const ClapPlugin, u32, *const c_char, *mut f64) -> bool,
    flush: unsafe extern "C" fn(*const ClapPlugin, *const c_void, *const c_void),
}

/// `clap_param_info_t`.
#[repr(C)]
pub struct ClapParamInfo {
    id: u32,
    flags: u32,
    cookie: *mut c_void,
    name: [c_char; 256],
    module: [c_char; 1024],
    min_value: f64,
    max_value: f64,
    default_value: f64,
}

/// Per-instance state, owned through `ClapPlugin::plugin_data`.
struct PluginState {
    gain: f32,
}

/// Wrapper so raw-pointer statics can be shared. The data is read-only
/// string literals and function pointers, so this is sound.
struct Static<T>(T);
unsafe impl<T> Sync for Static<T> {}

const fn cstr(bytes: &'static [u8]) -> *const c_char {
    bytes.as_ptr() as *const c_char
}

static FEATURES: Static<[*const c_char; 2]> = Static([cstr(b"audio-effect\0"), ptr::null()]);

static DESCRIPTOR: Static<ClapPluginDescriptor> = Static(ClapPluginDescriptor {
    clap_version: CLAP_VERSION,
    id: cstr(b"tpt.test.gain\0"),
    name: cstr(b"TPT Test Gain\0"),
    vendor: cstr(b"TPT Solutions\0"),
    url: cstr(b"\0"),
    manual_url: cstr(b"\0"),
    support_url: cstr(b"\0"),
    version: cstr(b"0.0.0\0"),
    description: cstr(b"Gain with one parameter, for host tests only\0"),
    features: FEATURES.0.as_ptr(),
});

unsafe extern "C" fn plugin_init(_: *const ClapPlugin) -> bool {
    true
}

unsafe extern "C" fn plugin_destroy(plugin: *const ClapPlugin) {
    // SAFETY: `factory_create` made both allocations with `Box::into_raw`, and
    // the host calls `destroy` exactly once.
    let plugin = Box::from_raw(plugin as *mut ClapPlugin);
    drop(Box::from_raw(plugin.plugin_data as *mut PluginState));
}

unsafe extern "C" fn plugin_activate(_: *const ClapPlugin, _: f64, _: u32, _: u32) -> bool {
    true
}

unsafe extern "C" fn plugin_noop(_: *const ClapPlugin) {}

unsafe extern "C" fn plugin_start(_: *const ClapPlugin) -> bool {
    true
}

unsafe extern "C" fn plugin_get_extension(
    _: *const ClapPlugin,
    id: *const c_char,
) -> *const c_void {
    if id.is_null() {
        return ptr::null();
    }
    let id = CStr::from_ptr(id).to_bytes();
    if id == AUDIO_PORTS_ID {
        &AUDIO_PORTS as *const ClapPluginAudioPorts as *const c_void
    } else if id == PARAMS_ID {
        &PARAMS as *const ClapPluginParams as *const c_void
    } else {
        ptr::null()
    }
}

/// Reads a `T` at byte `offset` from an event, without assuming alignment.
///
/// # Safety
/// `header` must point to an event at least `offset + size_of::<T>()` bytes long.
unsafe fn read_at<T: Copy>(header: *const ClapEventHeader, offset: usize) -> T {
    ptr::read_unaligned((header as *const u8).add(offset) as *const T)
}

/// Applies one event to the plugin state. Unknown events are ignored.
unsafe fn apply_event(state: &mut PluginState, header: *const ClapEventHeader) {
    if (*header).space_id != CORE_EVENT_SPACE_ID {
        return;
    }
    match (*header).kind {
        EVENT_PARAM_VALUE => {
            // clap_event_param_value: param_id at 16, value (f64) at 48.
            let id: u32 = read_at(header, 16);
            let value: f64 = read_at(header, 48);
            if id == PARAM_ID_GAIN {
                state.gain = value as f32;
            }
        }
        EVENT_NOTE_ON => {
            // clap_event_note: velocity (f64) at 32.
            let velocity: f64 = read_at(header, 32);
            state.gain = velocity as f32;
        }
        _ => {}
    }
}

/// Multiplies channels `from..to` of the block by `gain`.
unsafe fn render(
    input: &ClapAudioBuffer,
    output: &ClapAudioBuffer,
    channels: usize,
    from: usize,
    to: usize,
    gain: f32,
) {
    for c in 0..channels {
        let src = *input.data32.add(c);
        let dst = *output.data32.add(c);
        for i in from..to {
            // Read before write, so in-place processing (src == dst) works.
            *dst.add(i) = *src.add(i) * gain;
        }
    }
}

unsafe extern "C" fn plugin_process(plugin: *const ClapPlugin, process: *const ClapProcess) -> i32 {
    let process = &*process;
    let state = &mut *((*plugin).plugin_data as *mut PluginState);
    if process.audio_inputs_count == 0
        || process.audio_outputs_count == 0
        || process.audio_inputs.is_null()
        || process.audio_outputs.is_null()
    {
        return CLAP_PROCESS_CONTINUE;
    }
    let input = &*process.audio_inputs;
    let output = &*process.audio_outputs;
    let channels = input.channel_count.min(output.channel_count) as usize;
    let frames = process.frames_count as usize;

    let events = process.in_events;
    let count = if events.is_null() {
        0
    } else {
        ((*events).size)(events)
    };

    // Split the block at event times so each event takes effect on its frame.
    let mut next_event = 0;
    let mut cursor = 0;
    while cursor < frames {
        while next_event < count {
            let header = ((*events).get)(events, next_event);
            if (*header).time as usize > cursor {
                break;
            }
            apply_event(state, header);
            next_event += 1;
        }
        let stop = if next_event < count {
            let header = ((*events).get)(events, next_event);
            ((*header).time as usize).min(frames)
        } else {
            frames
        };
        render(input, output, channels, cursor, stop, state.gain);
        cursor = stop;
    }
    CLAP_PROCESS_CONTINUE
}

unsafe extern "C" fn params_count(_: *const ClapPlugin) -> u32 {
    1
}

/// Copies `src` into a fixed C char buffer and NUL-terminates it.
fn copy_str(dst: &mut [c_char], src: &[u8]) {
    dst.fill(0);
    let len = src.len().min(dst.len() - 1);
    for (d, s) in dst[..len].iter_mut().zip(&src[..len]) {
        *d = *s as c_char;
    }
}

unsafe extern "C" fn params_get_info(
    _: *const ClapPlugin,
    index: u32,
    info: *mut ClapParamInfo,
) -> bool {
    if index != 0 || info.is_null() {
        return false;
    }
    let info = &mut *info;
    info.id = PARAM_ID_GAIN;
    info.flags = CLAP_PARAM_IS_AUTOMATABLE;
    info.cookie = ptr::null_mut();
    copy_str(&mut info.name, b"Gain");
    copy_str(&mut info.module, b"");
    info.min_value = 0.0;
    info.max_value = 1.0;
    info.default_value = f64::from(DEFAULT_GAIN);
    true
}

unsafe extern "C" fn params_get_value(plugin: *const ClapPlugin, id: u32, value: *mut f64) -> bool {
    if id != PARAM_ID_GAIN || value.is_null() {
        return false;
    }
    let state = &*((*plugin).plugin_data as *const PluginState);
    *value = f64::from(state.gain);
    true
}

unsafe extern "C" fn params_value_to_text(
    _: *const ClapPlugin,
    _: u32,
    _: f64,
    _: *mut c_char,
    _: u32,
) -> bool {
    false
}

unsafe extern "C" fn params_text_to_value(
    _: *const ClapPlugin,
    _: u32,
    _: *const c_char,
    _: *mut f64,
) -> bool {
    false
}

/// Parameter changes arrive through `process`, so there is nothing to flush.
unsafe extern "C" fn params_flush(_: *const ClapPlugin, _: *const c_void, _: *const c_void) {}

static AUDIO_PORTS: ClapPluginAudioPorts = ClapPluginAudioPorts {
    count: ports_count,
    get: ports_get,
};

unsafe extern "C" fn ports_count(_: *const ClapPlugin, _is_input: bool) -> u32 {
    1
}

unsafe extern "C" fn ports_get(
    _: *const ClapPlugin,
    index: u32,
    is_input: bool,
    info: *mut ClapAudioPortInfo,
) {
    if index != 0 || info.is_null() {
        return;
    }
    let info = &mut *info;
    info.id = if is_input { 0 } else { 1 };
    copy_str(&mut info.name, if is_input { b"in" } else { b"out" });
    info.flags = CLAP_AUDIO_PORT_IS_MAIN;
    info.channel_count = 2;
    info.port_type = cstr(b"stereo\0");
    info.in_place_pair = CLAP_INVALID_ID;
}

static PARAMS: ClapPluginParams = ClapPluginParams {
    count: params_count,
    get_info: params_get_info,
    get_value: params_get_value,
    value_to_text: params_value_to_text,
    text_to_value: params_text_to_value,
    flush: params_flush,
};

unsafe extern "C" fn factory_count(_: *const ClapPluginFactory) -> u32 {
    1
}

unsafe extern "C" fn factory_descriptor(
    _: *const ClapPluginFactory,
    index: u32,
) -> *const ClapPluginDescriptor {
    if index == 0 {
        &DESCRIPTOR.0
    } else {
        ptr::null()
    }
}

unsafe extern "C" fn factory_create(
    _: *const ClapPluginFactory,
    _host: *const c_void,
    plugin_id: *const c_char,
) -> *const ClapPlugin {
    if plugin_id.is_null() || CStr::from_ptr(plugin_id).to_bytes() != PLUGIN_ID {
        return ptr::null();
    }
    let state = Box::into_raw(Box::new(PluginState { gain: DEFAULT_GAIN }));
    let plugin = ClapPlugin {
        desc: &DESCRIPTOR.0,
        plugin_data: state as *mut c_void,
        init: plugin_init,
        destroy: plugin_destroy,
        activate: plugin_activate,
        deactivate: plugin_noop,
        start_processing: plugin_start,
        stop_processing: plugin_noop,
        reset: plugin_noop,
        process: plugin_process,
        get_extension: plugin_get_extension,
        on_main_thread: plugin_noop,
    };
    Box::into_raw(Box::new(plugin))
}

static FACTORY: ClapPluginFactory = ClapPluginFactory {
    get_plugin_count: factory_count,
    get_plugin_descriptor: factory_descriptor,
    create_plugin: factory_create,
};

unsafe extern "C" fn entry_init(_: *const c_char) -> bool {
    true
}

unsafe extern "C" fn entry_deinit() {}

unsafe extern "C" fn entry_get_factory(factory_id: *const c_char) -> *const c_void {
    if !factory_id.is_null() && CStr::from_ptr(factory_id).to_bytes() == FACTORY_ID {
        &FACTORY as *const ClapPluginFactory as *const c_void
    } else {
        ptr::null()
    }
}

/// The symbol CLAP hosts look up when loading a bundle.
#[no_mangle]
pub static clap_entry: ClapPluginEntry = ClapPluginEntry {
    clap_version: CLAP_VERSION,
    init: entry_init,
    deinit: entry_deinit,
    get_factory: entry_get_factory,
};
