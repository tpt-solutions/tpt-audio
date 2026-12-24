//! Hosts a real `.clap` binary, built from `tests/fixtures/clap-gain`.
//!
//! The unit tests in `clap_host.rs` never load a plugin, so this is the only
//! check that the host can load, activate, process, and send events to a real
//! bundle. The fixture's gain starts at 0.5 and has one parameter, so these
//! tests cover parameter values and note delivery as well.
//!
//! The tests need the fixture built and its path in `TPT_CLAP_GAIN_FIXTURE`.
//! Without the variable they are skipped, so a plain `cargo test` still passes.
//! CI sets the variable in the `clap` job.

#![cfg(feature = "clap")]

use std::path::PathBuf;

use tpt_av_audio_plugin::clap_host::ClapPluginNode;
use tpt_av_audio_plugin::HostedPlugin;
use tpt_av_audio_utils::AudioBuffer;

/// Gain the fixture starts with. Must match `DEFAULT_GAIN` in the fixture source.
const DEFAULT_GAIN: f32 = 0.5;

/// Returns the loaded fixture, or `None` (after logging) when the test is skipped.
fn load_fixture() -> Option<ClapPluginNode> {
    let Some(path) = std::env::var_os("TPT_CLAP_GAIN_FIXTURE").map(PathBuf::from) else {
        eprintln!("skipped: set TPT_CLAP_GAIN_FIXTURE to the built clap-gain .clap bundle");
        return None;
    };
    assert!(
        path.is_file(),
        "TPT_CLAP_GAIN_FIXTURE points at a missing file: {}",
        path.display()
    );
    Some(ClapPluginNode::load(&path, 48_000.0, 2, 512).expect("load fixture plugin"))
}

/// A stereo block of constant `level`.
fn constant_block(frames: usize, level: f32) -> AudioBuffer {
    let mut buffer = AudioBuffer::new(frames, 2);
    buffer.data.fill(level);
    buffer
}

/// Asserts that every frame in `range` of `buffer` equals `expected`.
fn assert_frames(buffer: &AudioBuffer, range: std::ops::Range<usize>, expected: f32) {
    for frame in range {
        for ch in 0..2 {
            let sample = buffer.data[frame * 2 + ch];
            assert!(
                (sample - expected).abs() < 1e-6,
                "frame {frame} channel {ch} is {sample}, expected {expected}"
            );
        }
    }
}

#[test]
fn hosts_real_clap_binary_and_applies_its_processing() {
    let Some(mut node) = load_fixture() else {
        return;
    };
    assert_eq!(node.name(), "TPT Test Gain");
    assert_eq!(node.parameters().len(), 1);
    assert_eq!(node.parameters()[0].name, "Gain");
    assert_eq!(node.parameters()[0].default, DEFAULT_GAIN);

    let mut buffer = constant_block(256, 0.8);
    node.process(&mut buffer).expect("process one block");
    assert_frames(&buffer, 0..256, 0.8 * DEFAULT_GAIN);
}

#[test]
fn parameter_change_takes_effect_at_its_frame() {
    let Some(mut node) = load_fixture() else {
        return;
    };
    let gain_id = node.parameters()[0].id;

    // Raise the gain to 1.0 at frame 256 of a 512-frame block.
    node.set_parameter_at(gain_id, 1.0, 256);
    let mut buffer = constant_block(512, 0.8);
    node.process(&mut buffer).expect("process one block");

    assert_frames(&buffer, 0..256, 0.8 * DEFAULT_GAIN);
    assert_frames(&buffer, 256..512, 0.8);
}

#[test]
fn note_on_event_is_delivered_to_the_plugin() {
    let Some(mut node) = load_fixture() else {
        return;
    };

    // The fixture sets its gain to the note velocity, so 0.25 gives 0.8 * 0.25.
    node.note_on(0, 60, 0.25);
    let mut buffer = constant_block(256, 0.8);
    node.process(&mut buffer).expect("process one block");
    assert_frames(&buffer, 0..256, 0.8 * 0.25);
}
