//! A minimal CLAP audio-effect plugin for testing `tpt-av-audio-plugin`'s host
//! against a real `.clap` binary.
//!
//! It multiplies every sample by [`GAIN`]. It has no parameters, no extensions,
//! and ignores note and parameter events. It is test-only and never published.
//!
//! The structs below mirror the CLAP C ABI (version 1.2) for the subset used
//! here. Field order and types must match `clap/*.h` exactly.

#![allow(clippy::missing_safety_doc)]

use std::ffi::{c_char, c_void, CStr};
use std::ptr;

/// Fixed gain applied by this plugin. The host test expects this value.
pub const GAIN: f32 = 0.5;

const CLAP_PROCESS_CONTINUE: i32 = 1;
const PLUGIN_ID: &[u8] = b"tpt.test.gain";
const FACTORY_ID: &[u8] = b"clap.plugin-factory";
const AUDIO_PORTS_ID: &[u8] = b"clap.audio-ports";
const CLAP_INVALID_ID: u32 = u32::MAX;
const CLAP_AUDIO_PORT_IS_MAIN: u32 = 1 << 0;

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
    // one pointer wide. clack-host 0.2 (via clap-sys 0.5 and 0.6) declares them
    // as two fields, which moves `channel_count`. See tests/clap_fixture.rs.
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
    in_events: *const c_void,
    out_events: *const c_void,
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
    let name: &[u8] = if is_input { b"in\0" } else { b"out\0" };
    let info = &mut *info;
    info.id = if is_input { 0 } else { 1 };
    info.name = [0; 256];
    for (dst, src) in info.name.iter_mut().zip(name) {
        *dst = *src as c_char;
    }
    info.flags = CLAP_AUDIO_PORT_IS_MAIN;
    info.channel_count = 2;
    info.port_type = cstr(b"stereo\0");
    info.in_place_pair = CLAP_INVALID_ID;
}

static AUDIO_PORTS: ClapPluginAudioPorts = ClapPluginAudioPorts {
    count: ports_count,
    get: ports_get,
};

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
    description: cstr(b"Fixed 0.5 gain, for host tests only\0"),
    features: FEATURES.0.as_ptr(),
});

unsafe extern "C" fn plugin_init(_: *const ClapPlugin) -> bool {
    true
}

unsafe extern "C" fn plugin_destroy(plugin: *const ClapPlugin) {
    // SAFETY: `create_plugin` created this with `Box::into_raw`, and the host
    // calls `destroy` exactly once.
    drop(Box::from_raw(plugin as *mut ClapPlugin));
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
    if !id.is_null() && CStr::from_ptr(id).to_bytes() == AUDIO_PORTS_ID {
        &AUDIO_PORTS as *const ClapPluginAudioPorts as *const c_void
    } else {
        ptr::null()
    }
}

unsafe extern "C" fn plugin_process(_: *const ClapPlugin, process: *const ClapProcess) -> i32 {
    let process = &*process;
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
    for c in 0..channels {
        let src = *input.data32.add(c);
        let dst = *output.data32.add(c);
        for i in 0..frames {
            // Read before write, so in-place processing (src == dst) works.
            *dst.add(i) = *src.add(i) * GAIN;
        }
    }
    CLAP_PROCESS_CONTINUE
}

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
    let plugin = ClapPlugin {
        desc: &DESCRIPTOR.0,
        plugin_data: ptr::null_mut(),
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
