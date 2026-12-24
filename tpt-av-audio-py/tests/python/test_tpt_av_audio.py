"""Tests for the tpt_av_audio Python bindings.

Run after building the wheel with maturin (see README.md):

    python -m pytest tests/python
"""

import wave

import numpy as np
import pytest

import tpt_av_audio as tav


def write_tone(path, frames, channels=2, sample_rate=48_000, level=12_000):
    """Writes a constant-level 16-bit PCM WAV with the standard library."""
    with wave.open(str(path), "wb") as w:
        w.setnchannels(channels)
        w.setsampwidth(2)
        w.setframerate(sample_rate)
        w.writeframes(np.full(frames * channels, level, dtype="<i2").tobytes())
    return path


def make_session(tmp_path, frames=8_000):
    tone = write_tone(tmp_path / "tone.wav", frames)
    session = tav.Session("demo", 48_000)
    track = session.add_track("lead")
    asset = session.add_asset(tone)
    clip = session.add_clip(track, asset, 0, frames)
    return session, track, asset, clip


def test_format_enum_is_exposed_with_equality():
    assert tav.Format.FLAC24 == tav.Format.FLAC24
    assert tav.Format.PCM16 != tav.Format.FLOAT32
    assert {tav.Format.PCM16, tav.Format.PCM24, tav.Format.FLOAT32, tav.Format.FLAC16, tav.Format.FLAC24}


def test_session_render_and_inspect_round_trip(tmp_path):
    session, _, _, _ = make_session(tmp_path)
    assert session.duration_frames() == 8_000
    assert session.validate() == (0, 0)

    out = tmp_path / "mix.wav"
    session.render(out, tav.Format.PCM16)
    info = tav.inspect(out)
    assert info == tav.AudioInfo(sample_rate=48_000, channels=2, frames=8_000)
    assert "frames=8000" in repr(info)


def test_session_save_and_load_keeps_its_length(tmp_path):
    session, _, _, _ = make_session(tmp_path)
    doc = tmp_path / "session.json"
    session.save(doc)
    loaded = tav.Session.load(doc)
    assert loaded.duration_frames() == 8_000


def test_validate_counts_a_clip_whose_source_has_gone(tmp_path):
    session, _, _, _ = make_session(tmp_path)
    (tmp_path / "tone.wav").unlink()
    assert session.validate() == (1, 0)


def test_convert_writes_flac_and_wav_inspects(tmp_path):
    src = write_tone(tmp_path / "src.wav", 5_000, channels=1)
    flac = tmp_path / "out.flac"
    tav.convert(src, flac, tav.Format.FLAC24)
    assert flac.read_bytes()[:4] == b"fLaC"


def test_engine_render_returns_a_block_shaped_float32_array(tmp_path):
    session, _, _, _ = make_session(tmp_path)
    engine = tav.Engine(session, block_frames=256, channels=2)
    assert (engine.block_frames, engine.channels) == (256, 2)
    block = engine.render()
    assert isinstance(block, np.ndarray)
    assert block.dtype == np.float32
    assert block.shape == (256, 2)
    assert np.abs(block).max() > 0.1, "the clip starts at frame 0 and should be audible"


def test_engine_render_reuses_an_out_array(tmp_path):
    session, _, _, _ = make_session(tmp_path)
    engine = tav.Engine(session, block_frames=128, channels=2)
    out = np.zeros((128, 2), dtype=np.float32)
    returned = engine.render(out=out)
    assert returned is out
    assert np.abs(out).max() > 0.1


def test_engine_rejects_an_out_array_of_the_wrong_shape(tmp_path):
    session, _, _, _ = make_session(tmp_path)
    engine = tav.Engine(session, block_frames=128, channels=2)
    with pytest.raises(ValueError, match="out must have shape"):
        engine.render(out=np.zeros((64, 2), dtype=np.float32))


def test_engine_edits_undo_redo_and_playhead(tmp_path):
    session, track, asset, clip = make_session(tmp_path)
    engine = tav.Engine(session, block_frames=256, channels=2)
    assert np.abs(engine.render()).max() > 0.1  # the clip is audible at the start
    assert engine.position() == 256

    engine.seek(0)
    engine.remove_clip(track, clip)
    assert engine.can_undo()
    silent = engine.render()
    assert np.all(silent == 0)

    assert engine.undo() is True
    engine.seek(0)
    assert np.abs(engine.render()).max() > 0.1

    assert engine.redo() is True
    assert engine.undo() is True
    assert engine.redo() is True
    assert engine.redo() is False


def test_engine_add_clip_is_undoable(tmp_path):
    tone = write_tone(tmp_path / "tone.wav", 4_000)
    session = tav.Session("empty", 48_000)
    track = session.add_track("t")
    asset = session.add_asset(tone)
    engine = tav.Engine(session, block_frames=256, channels=2)
    clip = engine.add_clip(track, asset, 0, 4_000)
    assert clip >= 1
    assert np.abs(engine.render()).max() > 0.1
    assert engine.undo() is True
    engine.seek(0)
    assert np.all(engine.render() == 0)


def test_engine_load_asset_and_save(tmp_path):
    tone = write_tone(tmp_path / "tone.wav", 1_000)
    session = tav.Session("save", 48_000)
    engine = tav.Engine(session, block_frames=64, channels=2)
    asset = engine.load_asset(tone)
    assert asset >= 1
    doc = tmp_path / "engine.json"
    engine.save(doc)
    assert tav.Session.load(doc).duration_frames() == 0


def test_invalid_arguments_raise_value_error(tmp_path):
    with pytest.raises(ValueError, match="sample_rate"):
        tav.Session("bad", 0)
    session = tav.Session("ok", 48_000)
    with pytest.raises(ValueError, match="duration_frames"):
        session.add_clip(1, 1, 0, 0)
    with pytest.raises(ValueError, match="block_frames"):
        tav.Engine(session, block_frames=0, channels=2)


def test_unknown_ids_raise_key_error(tmp_path):
    session = tav.Session("ids", 48_000)
    session.add_track("t")
    with pytest.raises(KeyError):
        session.add_clip(1, 99, 0, 10)
    engine = tav.Engine(session, block_frames=64, channels=2)
    with pytest.raises(KeyError):
        engine.add_clip(1, 99, 0, 10)


def test_missing_files_raise_os_error(tmp_path):
    with pytest.raises(OSError):
        tav.Session.load(tmp_path / "nope.json")
    with pytest.raises(OSError):
        tav.inspect(tmp_path / "nope.wav")


def test_wrong_format_type_is_a_type_error(tmp_path):
    session, _, _, _ = make_session(tmp_path)
    with pytest.raises(TypeError):
        session.render(tmp_path / "x.wav", "pcm16")
