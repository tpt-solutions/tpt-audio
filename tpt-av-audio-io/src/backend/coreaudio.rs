//! CoreAudio backend (macOS).
//!
//! - Enumeration: the AudioObject HAL (`AudioObjectGetPropertyData`) lists
//!   devices, channel counts, sample rates and the default devices. Device
//!   ids are the CoreAudio UID strings.
//! - Playback and capture: AUHAL units (`kAudioUnitSubType_HALOutput`). The
//!   output unit pulls from a render callback; the input unit pushes from an
//!   input callback via `AudioUnitRender`. Samples cross to the stream driver
//!   thread through a lock-free [`SampleRing`].
//!
//! The C functions used here are declared by hand, so the crate needs no
//! bindgen step or SDK-specific build script. The AU chooses the callback
//! size; `StreamConfig::buffer_size` is not forwarded to the device, and the
//! ring absorbs the difference.
//!
//! Loopback capture of an output device is not supported.

#![allow(non_snake_case)]

use std::ffi::{c_char, c_void};
use std::mem::size_of;
use std::ptr;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use tpt_av_audio_utils::{AudioBuffer, AudioError};

use crate::device::{AudioDevice, DeviceId, Direction};
use crate::ring::SampleRing;
use crate::stream::{DeviceReader, DeviceWriter, StreamConfig};

/// Ring capacity in callback periods of the requested buffer size.
const RING_PERIODS: usize = 8;
/// Largest callback the input unit is expected to deliver, in frames.
const MAX_CALLBACK_FRAMES: usize = 4096;
const BUFFER_SIZES: [usize; 4] = [128, 256, 512, 1_024];
const COMMON_RATES: [u32; 4] = [44_100, 48_000, 88_200, 96_000];

type OSStatus = i32;
type AudioObjectID = u32;
type AudioUnit = *mut c_void;
type AudioComponent = *mut c_void;
type CFStringRef = *const c_void;
type AURenderCallback = unsafe extern "C" fn(
    *mut c_void,
    *mut u32,
    *const c_void,
    u32,
    u32,
    *mut CaBufferList,
) -> OSStatus;

const PARAM_ERR: OSStatus = -50;
const NO_ERR: OSStatus = 0;

const fn fourcc(s: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*s)
}

// AudioObject (HAL) identifiers.
const SYSTEM_OBJECT: AudioObjectID = 1;
const SCOPE_GLOBAL: u32 = fourcc(b"glob");
const SCOPE_INPUT: u32 = fourcc(b"inpt");
const SCOPE_OUTPUT: u32 = fourcc(b"outp");
const ELEMENT_MAIN: u32 = 0;
const PROP_DEVICES: u32 = fourcc(b"dev#");
const PROP_DEFAULT_OUTPUT: u32 = fourcc(b"dOut");
const PROP_DEFAULT_INPUT: u32 = fourcc(b"dIn ");
const PROP_STREAM_CONFIG: u32 = fourcc(b"slay");
const PROP_DEVICE_NAME: u32 = fourcc(b"lnam");
const PROP_DEVICE_UID: u32 = fourcc(b"uid ");
const PROP_AVAILABLE_RATES: u32 = fourcc(b"nsr#");

// AudioUnit identifiers and properties.
const AU_TYPE_OUTPUT: u32 = fourcc(b"auou");
const AU_SUB_HAL_OUTPUT: u32 = fourcc(b"ahal");
const AU_MANUFACTURER_APPLE: u32 = fourcc(b"appl");
const AU_SCOPE_GLOBAL: u32 = 0;
const AU_SCOPE_INPUT: u32 = 1;
const AU_SCOPE_OUTPUT: u32 = 2;
const PROP_STREAM_FORMAT: u32 = 8;
const PROP_SET_RENDER_CALLBACK: u32 = 23;
const PROP_CURRENT_DEVICE: u32 = 2000;
const PROP_ENABLE_IO: u32 = 2003;
const PROP_SET_INPUT_CALLBACK: u32 = 2005;

const FORMAT_LINEAR_PCM: u32 = fourcc(b"lpcm");
/// `kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked`.
const FORMAT_FLAGS_FLOAT_PACKED: u32 = 1 | 8;
const CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

#[repr(C)]
struct AudioObjectPropertyAddress {
    selector: u32,
    scope: u32,
    element: u32,
}

#[repr(C)]
struct AudioComponentDescription {
    component_type: u32,
    component_sub_type: u32,
    component_manufacturer: u32,
    component_flags: u32,
    component_flags_mask: u32,
}

#[repr(C)]
struct AudioStreamBasicDescription {
    sample_rate: f64,
    format_id: u32,
    format_flags: u32,
    bytes_per_packet: u32,
    frames_per_packet: u32,
    bytes_per_frame: u32,
    channels_per_frame: u32,
    bits_per_channel: u32,
    reserved: u32,
}

#[repr(C)]
struct CaBuffer {
    number_channels: u32,
    data_byte_size: u32,
    data: *mut c_void,
}

/// Single-buffer `AudioBufferList`, which is all the interleaved units use.
#[repr(C)]
struct CaBufferList {
    number_buffers: u32,
    buffers: [CaBuffer; 1],
}

#[repr(C)]
struct AURenderCallbackStruct {
    input_proc: AURenderCallback,
    input_proc_ref_con: *mut c_void,
}

#[link(name = "AudioToolbox", kind = "framework")]
extern "C" {
    fn AudioComponentFindNext(
        component: AudioComponent,
        desc: *const AudioComponentDescription,
    ) -> AudioComponent;
    fn AudioComponentInstanceNew(component: AudioComponent, out: *mut AudioUnit) -> OSStatus;
    fn AudioComponentInstanceDispose(unit: AudioUnit) -> OSStatus;
    fn AudioUnitSetProperty(
        unit: AudioUnit,
        property: u32,
        scope: u32,
        element: u32,
        data: *const c_void,
        size: u32,
    ) -> OSStatus;
    fn AudioUnitInitialize(unit: AudioUnit) -> OSStatus;
    fn AudioUnitUninitialize(unit: AudioUnit) -> OSStatus;
    fn AudioOutputUnitStart(unit: AudioUnit) -> OSStatus;
    fn AudioOutputUnitStop(unit: AudioUnit) -> OSStatus;
    fn AudioUnitRender(
        unit: AudioUnit,
        flags: *mut u32,
        timestamp: *const c_void,
        bus: u32,
        frames: u32,
        data: *mut CaBufferList,
    ) -> OSStatus;
}

#[link(name = "CoreAudio", kind = "framework")]
extern "C" {
    fn AudioObjectGetPropertyDataSize(
        object: AudioObjectID,
        address: *const AudioObjectPropertyAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        out_size: *mut u32,
    ) -> OSStatus;
    fn AudioObjectGetPropertyData(
        object: AudioObjectID,
        address: *const AudioObjectPropertyAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        io_size: *mut u32,
        data: *mut c_void,
    ) -> OSStatus;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFStringGetLength(s: CFStringRef) -> isize;
    fn CFStringGetCString(s: CFStringRef, buf: *mut c_char, size: isize, encoding: u32) -> u8;
    fn CFRelease(cf: *const c_void);
}

fn check(status: OSStatus, what: &str) -> Result<(), AudioError> {
    if status == NO_ERR {
        Ok(())
    } else {
        Err(AudioError::Backend(format!(
            "{what} failed: OSStatus {status}"
        )))
    }
}

/// Reads a HAL property into raw bytes, sizing the buffer first.
fn hal_bytes(object: AudioObjectID, selector: u32, scope: u32) -> Result<Vec<u8>, AudioError> {
    let address = AudioObjectPropertyAddress {
        selector,
        scope,
        element: ELEMENT_MAIN,
    };
    let mut size = 0u32;
    // SAFETY: `address` and `size` are valid for the duration of the call.
    check(
        unsafe { AudioObjectGetPropertyDataSize(object, &address, 0, ptr::null(), &mut size) },
        "AudioObjectGetPropertyDataSize",
    )?;
    let mut bytes = vec![0u8; size as usize];
    // SAFETY: `bytes` has exactly `size` writable bytes.
    check(
        unsafe {
            AudioObjectGetPropertyData(
                object,
                &address,
                0,
                ptr::null(),
                &mut size,
                bytes.as_mut_ptr() as *mut c_void,
            )
        },
        "AudioObjectGetPropertyData",
    )?;
    bytes.truncate(size as usize);
    Ok(bytes)
}

fn hal_u32(object: AudioObjectID, selector: u32, scope: u32) -> Result<u32, AudioError> {
    let bytes = hal_bytes(object, selector, scope)?;
    let word: [u8; 4] = bytes
        .get(..4)
        .and_then(|b| b.try_into().ok())
        .ok_or_else(|| AudioError::Backend("short HAL u32 property".into()))?;
    Ok(u32::from_ne_bytes(word))
}

fn hal_device_ids(
    object: AudioObjectID,
    selector: u32,
    scope: u32,
) -> Result<Vec<AudioObjectID>, AudioError> {
    Ok(hal_bytes(object, selector, scope)?
        .chunks_exact(4)
        .map(|c| u32::from_ne_bytes([c[0], c[1], c[2], c[3]]))
        .collect())
}

/// Reads a CFString-valued property and copies it into a Rust `String`.
fn hal_string(object: AudioObjectID, selector: u32) -> Result<String, AudioError> {
    let address = AudioObjectPropertyAddress {
        selector,
        scope: SCOPE_GLOBAL,
        element: ELEMENT_MAIN,
    };
    let mut value: CFStringRef = ptr::null();
    let mut size = size_of::<CFStringRef>() as u32;
    // SAFETY: CoreAudio writes one CFStringRef into `value`. The caller owns
    // the returned reference and releases it below.
    check(
        unsafe {
            AudioObjectGetPropertyData(
                object,
                &address,
                0,
                ptr::null(),
                &mut size,
                &mut value as *mut CFStringRef as *mut c_void,
            )
        },
        "AudioObjectGetPropertyData(string)",
    )?;
    if value.is_null() {
        return Err(AudioError::Backend("null CFString property".into()));
    }
    // SAFETY: `value` is a valid CFString for this block and is released once.
    unsafe {
        let capacity = CFStringGetLength(value) * 4 + 1;
        let mut buf = vec![0u8; capacity as usize];
        let ok = CFStringGetCString(
            value,
            buf.as_mut_ptr() as *mut c_char,
            capacity,
            CF_STRING_ENCODING_UTF8,
        );
        CFRelease(value);
        if ok == 0 {
            return Err(AudioError::Backend("CFStringGetCString failed".into()));
        }
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        Ok(String::from_utf8_lossy(&buf[..end]).into_owned())
    }
}

/// Total channel count a device exposes in `scope`.
fn channel_count(device: AudioObjectID, scope: u32) -> Result<u32, AudioError> {
    let bytes = hal_bytes(device, PROP_STREAM_CONFIG, scope)?;
    // AudioBufferList on 64-bit: u32 count, 4 bytes padding, then 16-byte
    // AudioBuffer entries whose first field is the channel count.
    let read_u32 = |offset: usize| -> Option<u32> {
        bytes
            .get(offset..offset + 4)
            .map(|b| u32::from_ne_bytes([b[0], b[1], b[2], b[3]]))
    };
    let buffers = read_u32(0).unwrap_or(0) as usize;
    Ok((0..buffers).filter_map(|i| read_u32(8 + 16 * i)).sum())
}

/// Nominal sample rates a device supports, limited to the common rates.
fn sample_rates(device: AudioObjectID) -> Vec<u32> {
    let ranges: Vec<(f64, f64)> = hal_bytes(device, PROP_AVAILABLE_RATES, SCOPE_GLOBAL)
        .unwrap_or_default()
        .chunks_exact(16)
        .map(|c| {
            let min = f64::from_ne_bytes(c[0..8].try_into().unwrap_or([0; 8]));
            let max = f64::from_ne_bytes(c[8..16].try_into().unwrap_or([0; 8]));
            (min, max)
        })
        .collect();
    let rates: Vec<u32> = COMMON_RATES
        .into_iter()
        .filter(|&r| {
            ranges
                .iter()
                .any(|&(min, max)| min <= r as f64 && r as f64 <= max)
        })
        .collect();
    if rates.is_empty() {
        vec![48_000]
    } else {
        rates
    }
}

fn list_devices() -> Result<Vec<AudioDevice>, AudioError> {
    let default_output = hal_u32(SYSTEM_OBJECT, PROP_DEFAULT_OUTPUT, SCOPE_GLOBAL).unwrap_or(0);
    let default_input = hal_u32(SYSTEM_OBJECT, PROP_DEFAULT_INPUT, SCOPE_GLOBAL).unwrap_or(0);
    let ids = hal_device_ids(SYSTEM_OBJECT, PROP_DEVICES, SCOPE_GLOBAL)?;

    let mut devices = Vec::new();
    for id in ids {
        // A device without a UID cannot be addressed later, so skip it.
        let Ok(uid) = hal_string(id, PROP_DEVICE_UID) else {
            continue;
        };
        let name = hal_string(id, PROP_DEVICE_NAME).unwrap_or_else(|_| uid.clone());
        let rates = sample_rates(id);
        for (direction, scope, default) in [
            (Direction::Output, SCOPE_OUTPUT, default_output),
            (Direction::Input, SCOPE_INPUT, default_input),
        ] {
            let channels = channel_count(id, scope).unwrap_or(0) as u16;
            if channels == 0 {
                continue;
            }
            devices.push(AudioDevice {
                id: DeviceId::new(uid.clone()),
                name: name.clone(),
                direction,
                input_channels: if direction == Direction::Input {
                    channels
                } else {
                    0
                },
                output_channels: if direction == Direction::Output {
                    channels
                } else {
                    0
                },
                sample_rates: rates.clone(),
                buffer_sizes: BUFFER_SIZES.to_vec(),
                is_default: id == default,
            });
        }
    }
    Ok(devices)
}

/// Finds the HAL object id for a device UID.
fn object_for_uid(uid: &str) -> Result<AudioObjectID, AudioError> {
    hal_device_ids(SYSTEM_OBJECT, PROP_DEVICES, SCOPE_GLOBAL)?
        .into_iter()
        .find(|&id| hal_string(id, PROP_DEVICE_UID).is_ok_and(|u| u == uid))
        .ok_or_else(|| AudioError::DeviceNotFound(uid.to_string()))
}

/// Unsafe-free wrapper around the callback state pointer, freed by type.
unsafe fn drop_boxed<T>(p: *mut c_void) {
    // SAFETY: `p` came from `Box::into_raw` of a `T` in `HalUnit::attach`,
    // and is freed exactly once, in `HalUnit::drop`.
    drop(unsafe { Box::from_raw(p as *mut T) });
}

unsafe fn drop_nothing(_: *mut c_void) {}

/// Owns an AudioUnit and the callback state it points at. Dropping stops the
/// unit before freeing the state, so no callback can see freed memory.
struct HalUnit {
    unit: AudioUnit,
    state: *mut c_void,
    drop_state: unsafe fn(*mut c_void),
}

impl HalUnit {
    /// Creates an uninitialised HAL output AudioUnit.
    fn new() -> Result<Self, AudioError> {
        let desc = AudioComponentDescription {
            component_type: AU_TYPE_OUTPUT,
            component_sub_type: AU_SUB_HAL_OUTPUT,
            component_manufacturer: AU_MANUFACTURER_APPLE,
            component_flags: 0,
            component_flags_mask: 0,
        };
        // SAFETY: `desc` is a valid description for the call.
        let component = unsafe { AudioComponentFindNext(ptr::null_mut(), &desc) };
        if component.is_null() {
            return Err(AudioError::Backend(
                "HAL output audio unit not found".into(),
            ));
        }
        let mut unit: AudioUnit = ptr::null_mut();
        // SAFETY: `component` is non-null and `unit` is a valid out-pointer.
        check(
            unsafe { AudioComponentInstanceNew(component, &mut unit) },
            "AudioComponentInstanceNew",
        )?;
        Ok(Self {
            unit,
            state: ptr::null_mut(),
            drop_state: drop_nothing,
        })
    }

    /// Moves `state` to the heap and returns the pointer to pass as refcon.
    fn attach<T>(&mut self, state: T) -> *mut c_void {
        let p = Box::into_raw(Box::new(state)) as *mut c_void;
        self.state = p;
        self.drop_state = drop_boxed::<T>;
        p
    }

    fn set<T>(&self, property: u32, scope: u32, element: u32, value: &T) -> Result<(), AudioError> {
        // SAFETY: `value` points to one `T`, and the size matches.
        check(
            unsafe {
                AudioUnitSetProperty(
                    self.unit,
                    property,
                    scope,
                    element,
                    value as *const T as *const c_void,
                    size_of::<T>() as u32,
                )
            },
            "AudioUnitSetProperty",
        )
    }

    fn start(&self) -> Result<(), AudioError> {
        // SAFETY: the unit is configured by the caller and not yet initialised.
        check(
            unsafe { AudioUnitInitialize(self.unit) },
            "AudioUnitInitialize",
        )?;
        // SAFETY: the unit is initialised above.
        check(
            unsafe { AudioOutputUnitStart(self.unit) },
            "AudioOutputUnitStart",
        )
    }
}

impl Drop for HalUnit {
    fn drop(&mut self) {
        // SAFETY: the unit was created in `HalUnit::new` and is disposed once.
        // Stopping first guarantees no render callback runs after the state
        // is freed below.
        unsafe {
            AudioOutputUnitStop(self.unit);
            AudioUnitUninitialize(self.unit);
            AudioComponentInstanceDispose(self.unit);
            (self.drop_state)(self.state);
        }
    }
}

fn float_format(sample_rate: u32, channels: u16) -> AudioStreamBasicDescription {
    let bytes = 4 * channels as u32;
    AudioStreamBasicDescription {
        sample_rate: sample_rate as f64,
        format_id: FORMAT_LINEAR_PCM,
        format_flags: FORMAT_FLAGS_FLOAT_PACKED,
        bytes_per_packet: bytes,
        frames_per_packet: 1,
        bytes_per_frame: bytes,
        channels_per_frame: channels as u32,
        bits_per_channel: 32,
        reserved: 0,
    }
}

// --- Playback -------------------------------------------------------------

struct OutputState {
    ring: Arc<SampleRing>,
    read_pos: usize,
}

/// Render callback: copies queued samples into CoreAudio's buffer, padding
/// with silence on underrun.
unsafe extern "C" fn output_render(
    refcon: *mut c_void,
    _flags: *mut u32,
    _timestamp: *const c_void,
    _bus: u32,
    _frames: u32,
    io: *mut CaBufferList,
) -> OSStatus {
    // SAFETY: `refcon` is the `OutputState` owned by the writer's `HalUnit`,
    // which stops this callback before freeing it. CoreAudio passes a valid
    // buffer list for the duration of the call.
    unsafe {
        let state = &mut *(refcon as *mut OutputState);
        let buffer = &(*io).buffers[0];
        if buffer.data.is_null() {
            return PARAM_ERR;
        }
        let out = std::slice::from_raw_parts_mut(
            buffer.data as *mut f32,
            buffer.data_byte_size as usize / size_of::<f32>(),
        );
        let got = state.ring.pop(&mut state.read_pos, out);
        out[got..].fill(0.0);
    }
    NO_ERR
}

/// Playback sink over a HAL output unit.
pub struct CoreAudioWriter {
    /// Keeps the unit alive (and stopped on drop) for the writer's lifetime.
    _hal: HalUnit,
    ring: Arc<SampleRing>,
    write_pos: usize,
    channels: usize,
}

// SAFETY: the unit is only touched by `write`, which runs on the stream driver
// thread that owns this writer. The audio thread shares only the SPSC ring.
unsafe impl Send for CoreAudioWriter {}

impl CoreAudioWriter {
    /// Opens a playback unit on the device with UID `uid`.
    pub fn open(uid: &str, config: StreamConfig) -> Result<Self, AudioError> {
        let device = object_for_uid(uid)?;
        let channels = config.channels.max(1) as usize;
        let ring = Arc::new(SampleRing::new(
            config.buffer_size.max(1) * channels * RING_PERIODS,
        ));
        let mut hal = HalUnit::new()?;
        let refcon = hal.attach(OutputState {
            ring: Arc::clone(&ring),
            read_pos: 0,
        });
        hal.set(PROP_CURRENT_DEVICE, AU_SCOPE_GLOBAL, 0, &device)?;
        hal.set(
            PROP_STREAM_FORMAT,
            AU_SCOPE_INPUT,
            0,
            &float_format(config.sample_rate, channels as u16),
        )?;
        let callback = AURenderCallbackStruct {
            input_proc: output_render,
            input_proc_ref_con: refcon,
        };
        hal.set(PROP_SET_RENDER_CALLBACK, AU_SCOPE_INPUT, 0, &callback)?;
        hal.start()?;
        Ok(Self {
            _hal: hal,
            ring,
            write_pos: 0,
            channels,
        })
    }
}

impl DeviceWriter for CoreAudioWriter {
    fn write(&mut self, buffer: &AudioBuffer) -> Result<(), AudioError> {
        let total = (buffer.frames * self.channels).min(buffer.data.len());
        let mut src = &buffer.data[..total];
        while !src.is_empty() {
            let pushed = self.ring.push(&mut self.write_pos, src);
            src = &src[pushed..];
            if !src.is_empty() {
                // Ring full: wait for the audio thread to drain it.
                thread::sleep(Duration::from_millis(1));
            }
        }
        Ok(())
    }
}

// --- Capture --------------------------------------------------------------

struct InputState {
    unit: AudioUnit,
    ring: Arc<SampleRing>,
    write_pos: usize,
    channels: u32,
    scratch: Vec<f32>,
}

/// Input callback: renders the captured block into `scratch`, then queues it.
/// Samples are dropped if the reader falls behind.
unsafe extern "C" fn input_capture(
    refcon: *mut c_void,
    flags: *mut u32,
    timestamp: *const c_void,
    bus: u32,
    frames: u32,
    _io: *mut CaBufferList,
) -> OSStatus {
    // SAFETY: `refcon` is the `InputState` owned by the reader's `HalUnit`,
    // which stops this callback before freeing it. This callback is the only
    // code that touches the state while the unit runs.
    unsafe {
        let state = &mut *(refcon as *mut InputState);
        let n = frames as usize * state.channels as usize;
        if n == 0 || n > state.scratch.len() {
            return PARAM_ERR;
        }
        let mut list = CaBufferList {
            number_buffers: 1,
            buffers: [CaBuffer {
                number_channels: state.channels,
                data_byte_size: (n * size_of::<f32>()) as u32,
                data: state.scratch.as_mut_ptr() as *mut c_void,
            }],
        };
        let status = AudioUnitRender(state.unit, flags, timestamp, bus, frames, &mut list);
        if status != NO_ERR {
            return status;
        }
        let rendered = &state.scratch[..n];
        state.ring.push(&mut state.write_pos, rendered);
    }
    NO_ERR
}

/// Capture source over a HAL input unit.
pub struct CoreAudioReader {
    /// Keeps the unit alive (and stopped on drop) for the reader's lifetime.
    _hal: HalUnit,
    ring: Arc<SampleRing>,
    read_pos: usize,
    channels: usize,
}

// SAFETY: as for `CoreAudioWriter`; the reader is driven from one thread.
unsafe impl Send for CoreAudioReader {}

impl CoreAudioReader {
    /// Opens a capture unit on the input device with UID `uid`.
    pub fn open(uid: &str, config: StreamConfig) -> Result<Self, AudioError> {
        let device = object_for_uid(uid)?;
        let channels = config.channels.max(1) as usize;
        let ring = Arc::new(SampleRing::new(
            config.buffer_size.max(1) * channels * RING_PERIODS,
        ));
        let mut hal = HalUnit::new()?;
        // Element 1 is the input side, element 0 the output side. Capture
        // enables input and disables output.
        hal.set(PROP_ENABLE_IO, AU_SCOPE_INPUT, 1, &1u32)?;
        hal.set(PROP_ENABLE_IO, AU_SCOPE_OUTPUT, 0, &0u32)?;
        hal.set(PROP_CURRENT_DEVICE, AU_SCOPE_GLOBAL, 0, &device)?;
        hal.set(
            PROP_STREAM_FORMAT,
            AU_SCOPE_OUTPUT,
            1,
            &float_format(config.sample_rate, channels as u16),
        )?;
        let unit = hal.unit;
        let refcon = hal.attach(InputState {
            unit,
            ring: Arc::clone(&ring),
            write_pos: 0,
            channels: channels as u32,
            scratch: vec![0.0; MAX_CALLBACK_FRAMES * channels],
        });
        let callback = AURenderCallbackStruct {
            input_proc: input_capture,
            input_proc_ref_con: refcon,
        };
        hal.set(PROP_SET_INPUT_CALLBACK, AU_SCOPE_GLOBAL, 0, &callback)?;
        hal.start()?;
        Ok(Self {
            _hal: hal,
            ring,
            read_pos: 0,
            channels,
        })
    }
}

impl DeviceReader for CoreAudioReader {
    fn read(&mut self, buffer: &mut AudioBuffer) -> Result<(), AudioError> {
        let want = buffer.data.len();
        let mut filled = 0usize;
        while filled < want {
            filled += self
                .ring
                .pop(&mut self.read_pos, &mut buffer.data[filled..]);
            if filled < want {
                thread::sleep(Duration::from_millis(1));
            }
        }
        buffer.frames = want / self.channels;
        Ok(())
    }
}

/// macOS CoreAudio backend.
pub struct CoreAudioBackend;

impl CoreAudioBackend {
    /// Creates the backend. No system resources are held until a stream opens.
    pub fn new() -> Result<Self, AudioError> {
        Ok(Self)
    }
}

impl crate::backend::AudioBackend for CoreAudioBackend {
    fn name(&self) -> &'static str {
        "coreaudio"
    }

    fn enumerate_devices(&self) -> Result<Vec<AudioDevice>, AudioError> {
        list_devices()
    }

    fn open_output_writer(
        &self,
        device: &AudioDevice,
        config: StreamConfig,
    ) -> Result<Box<dyn DeviceWriter>, AudioError> {
        if device.direction != Direction::Output {
            return Err(AudioError::InvalidConfig(format!(
                "device '{}' is not an output device",
                device.name
            )));
        }
        Ok(Box::new(CoreAudioWriter::open(&device.id.0, config)?))
    }

    fn open_input_reader(
        &self,
        device: &AudioDevice,
        config: StreamConfig,
    ) -> Result<Box<dyn DeviceReader>, AudioError> {
        if device.direction != Direction::Input {
            return Err(AudioError::Unsupported(
                "CoreAudio loopback capture of an output device is not supported".into(),
            ));
        }
        Ok(Box::new(CoreAudioReader::open(&device.id.0, config)?))
    }
}
