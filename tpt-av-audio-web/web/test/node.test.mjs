// Tests the control instance (Preview) and the WAV decoder through the
// Node build of the wasm package. No browser is involved.
import { test } from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
// The nodejs build is CommonJS, so load it with require rather than an ESM import.
const { Preview, decode_wav } = createRequire(import.meta.url)("../pkg-node/tpt_av_audio_web.js");
import { makeWav } from "./fixtures.mjs";

const magic = (bytes, n) => String.fromCharCode(...bytes.slice(0, n));

test("decode_wav reads sample rate, channels and samples", () => {
  const wav = decode_wav(makeWav({ sampleRate: 44100, channels: 2, frames: 100, value: 0.25 }));
  assert.equal(wav.sample_rate, 44100);
  assert.equal(wav.channels, 2);
  const samples = wav.samples();
  assert.equal(samples.length, 200);
  assert.ok(Math.abs(samples[0] - 0.25) < 1e-3);
});

test("decode_wav rejects bytes that are not WAV", () => {
  assert.throws(() => decode_wav(new Uint8Array([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12])));
});

test("a clip renders audibly, then silence after undo", () => {
  const p = new Preview(48000, 128, 2);
  const asset = p.add_asset(48000, 1, new Float32Array(480).fill(0.5));
  const track = p.add_track();
  p.add_clip(track, asset, 0, 480);
  p.render();
  assert.equal(p.output_len(), 256);
  assert.equal(p.position(), 128);
  assert.ok(Math.abs(p.output()[0]) > 0.1, "left channel should carry the clip");

  assert.equal(p.undo(), true);
  p.seek(0);
  p.render();
  assert.ok(p.output().every((v) => v === 0), "undo should leave silence");
});

test("undo then redo restores the clip in the session", () => {
  const p = new Preview(48000, 128, 2);
  const asset = p.add_asset(48000, 1, new Float32Array(64).fill(0.1));
  const track = p.add_track();
  p.add_clip(track, asset, 0, 64);
  assert.equal(JSON.parse(p.session_json()).tracks[0].clips.length, 1);
  assert.equal(p.undo(), true);
  assert.equal(JSON.parse(p.session_json()).tracks[0].clips.length, 0);
  assert.equal(p.can_redo(), true);
  assert.equal(p.redo(), true);
  assert.equal(JSON.parse(p.session_json()).tracks[0].clips.length, 1);
});

test("two instances mint the same ids for the same commands", () => {
  const run = () => {
    const p = new Preview(48000, 128, 2);
    const asset = p.add_asset(48000, 1, new Float32Array(32));
    const track = p.add_track();
    return [asset, track, p.add_clip(track, asset, 0, 32)];
  };
  assert.deepEqual(run(), run());
});

test("export starts with the right container marker", () => {
  const p = new Preview(48000, 128, 2);
  const asset = p.add_asset(48000, 1, new Float32Array(256).fill(0.2));
  p.add_clip(p.add_track(), asset, 0, 256);
  assert.equal(magic(p.export("pcm16"), 4), "RIFF");
  assert.equal(magic(p.export("float32"), 4), "RIFF");
  assert.equal(magic(p.export("flac16"), 4), "fLaC");
  assert.equal(magic(p.export("flac24"), 4), "fLaC");
  assert.throws(() => p.export("mp3"));
});

test("waveform returns min and max pairs per column", () => {
  const p = new Preview(48000, 128, 1);
  const asset = p.add_asset(48000, 1, new Float32Array(4800).fill(0.5));
  const peaks = p.waveform(asset, 40);
  assert.equal(peaks.length, 80);
  for (let i = 0; i < peaks.length; i += 2) assert.ok(peaks[i] <= peaks[i + 1]);
});

test("invalid construction is rejected", () => {
  assert.throws(() => new Preview(0, 128, 2));
  assert.throws(() => new Preview(48000, 0, 2));
});

