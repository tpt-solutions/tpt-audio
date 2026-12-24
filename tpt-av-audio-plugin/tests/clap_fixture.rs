//! Hosts a real `.clap` binary, built from `tests/fixtures/clap-gain`.
//!
//! The unit tests in `clap_host.rs` never load a plugin, so this is the only
//! check that the host can load, activate, and process a real bundle.
//!
//! The test needs the fixture built and its path in `TPT_CLAP_GAIN_FIXTURE`.
//! Without the variable it is skipped, so a plain `cargo test` still passes.
//!
//! The fixture follows the CLAP C header, where `clap_audio_buffer`'s
//! `data32`/`data64` are a union. clack-host 0.2 (via clap-sys 0.5 and 0.6)
//! declares them as two fields. The host works around this by calling
//! `process` with its own `RawAudioBuffer`. Before that workaround this test
//! failed, because real plugins saw zero channels.

#![cfg(feature = "clap")]

use std::path::PathBuf;

use tpt_av_audio_plugin::clap_host::ClapPluginNode;
use tpt_av_audio_plugin::HostedPlugin;
use tpt_av_audio_utils::AudioBuffer;

/// Gain applied by the fixture plugin. Must match `GAIN` in the fixture source.
const FIXTURE_GAIN: f32 = 0.5;

#[test]
fn hosts_real_clap_binary_and_applies_its_processing() {
    let Some(path) = std::env::var_os("TPT_CLAP_GAIN_FIXTURE").map(PathBuf::from) else {
        eprintln!("skipped: set TPT_CLAP_GAIN_FIXTURE to the built clap-gain .clap bundle");
        return;
    };
    assert!(
        path.is_file(),
        "TPT_CLAP_GAIN_FIXTURE points at a missing file: {}",
        path.display()
    );

    let mut node = ClapPluginNode::load(&path, 48_000.0, 2, 512).expect("load fixture plugin");
    assert_eq!(node.name(), "TPT Test Gain");
    assert!(
        node.parameters().is_empty(),
        "fixture declares no parameters"
    );

    let mut buffer = AudioBuffer::new(256, 2);
    for sample in buffer.data.iter_mut() {
        *sample = 0.8;
    }
    node.process(&mut buffer).expect("process one block");

    for (i, sample) in buffer.data.iter().enumerate() {
        let expected = 0.8 * FIXTURE_GAIN;
        assert!(
            (sample - expected).abs() < 1e-6,
            "sample {i} is {sample}, expected {expected}"
        );
    }
}
