//! Cookbook: load a CLAP plugin as an effect in the engine graph.
//!
//! Needs the `clap` feature and a `.clap` bundle on disk. Loading a plugin runs
//! its own code, so only load plugins you trust.
//!
//! ```text
//! cargo run -p tpt-av-audio --example cookbook_clap_host --features clap -- path/to/plugin.clap
//! ```

use std::error::Error;
use std::path::Path;

use tpt_av_audio::core_engine::AudioNode;
use tpt_av_audio::plugin_bridge::HostedPluginAdapter;
use tpt_av_audio::utils::AudioBuffer;
use tpt_av_audio_plugin::clap_host::ClapPluginNode;
use tpt_av_audio_plugin::HostedPlugin;

fn main() -> Result<(), Box<dyn Error>> {
    let path = std::env::args()
        .nth(1)
        .ok_or("usage: cookbook_clap_host <plugin.clap>")?;

    // 48 kHz, stereo, up to 512 frames per block.
    let plugin = ClapPluginNode::load(Path::new(&path), 48_000.0, 2, 512)?;
    println!(
        "loaded \"{}\" with {} parameters",
        plugin.name(),
        plugin.parameters().len()
    );
    for p in plugin.parameters().iter().take(8) {
        println!(
            "  {:<24} default {:>8.3}  range [{:.3}, {:.3}]",
            p.name, p.default, p.min, p.max
        );
    }

    // Wrap the plugin as an AudioNode so it can sit in an AudioGraph.
    let mut node = HostedPluginAdapter::new(plugin, 2);
    let mut buffer = AudioBuffer::new(512, 2);
    // A simple test tone: constant 0.25 on both channels.
    for v in buffer.data.iter_mut() {
        *v = 0.25;
    }
    node.process(&mut buffer)?;
    println!(
        "processed one block through {}: peak {:.3}",
        node.name(),
        buffer.peak()
    );
    Ok(())
}
