//! Cookbook: undoable edits through the engine.
//!
//! Inserts a clip, moves it, then walks back and forward through the history.
//! No audio device is needed.
//!
//! ```text
//! cargo run -p tpt-av-audio --example cookbook_undo_redo
//! ```

use tpt_av_audio::timeline::edit::{InsertClipEdit, MoveClipEdit};
use tpt_av_audio::timeline::{Clip, ClipId, Session, TrackId};
use tpt_av_audio::Engine;

fn report(engine: &Engine, label: &str, track: TrackId, clip: ClipId) {
    let session = engine.session();
    let start = session
        .track(track)
        .and_then(|t| t.clip(clip))
        .map(|c| c.start_frame);
    println!(
        "{label:<16} clip start = {start:?}   can_undo={} can_redo={}",
        engine.can_undo(),
        engine.can_redo()
    );
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut engine = Engine::new(Session::new("undo-demo", 48_000), 512, 2)?;

    // A short synthetic asset: 0.1 s of constant signal.
    let asset = engine.insert_pcm("synth://blip", 48_000, 2, vec![0.25; 4_800 * 2])?;

    // Ids come from the session, so mint them there before handing it back.
    let mut session = engine.session();
    let track = session.add_track("drums");
    let clip_id = session.generate_clip_id();
    engine.set_session(session);

    let clip = Clip::new(clip_id, asset, 0, 4_800);
    engine.apply_edit(Box::new(InsertClipEdit::new(track, clip)))?;
    report(&engine, "insert", track, clip_id);

    engine.apply_edit(Box::new(MoveClipEdit::new(track, clip_id, 9_600)))?;
    report(&engine, "move to 9600", track, clip_id);

    engine.undo()?;
    report(&engine, "undo", track, clip_id);

    engine.redo()?;
    report(&engine, "redo", track, clip_id);

    Ok(())
}
