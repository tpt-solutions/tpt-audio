// Main-thread half of the browser preview.
//
// Two Preview engines run side by side. The AudioWorklet owns one and renders
// audio. This thread owns a mirror and draws the timeline and exports files.
// Every command is applied to both. The worklet's ack carries the id it minted,
// which must match the mirror's, so any divergence is reported.
import init, { Preview, decode_wav } from "./pkg/tpt_av_audio_web.js";

const PX_PER_SECOND = 50;
const RULER_HEIGHT = 20;
const TRACK_HEIGHT = 60;

const $ = (id) => document.getElementById(id);
const canvas = $("timeline");
const ctx2d = canvas.getContext("2d");

const state = {
  audio: null,
  node: null,
  mirror: null,
  nextReq: 1,
  pending: new Map(),
  assets: new Map(), // asset id -> { name, frames, sampleRate }
  waveforms: new Map(), // asset id -> min/max columns
  selected: null, // { track, clip }
  drag: null,
  playing: false,
  playhead: 0,
};

function setStatus(text, isError = false) {
  const el = $("status");
  el.textContent = text;
  el.className = isError ? "error" : "";
}

function fail(error) {
  setStatus(String(error?.message ?? error), true);
}

// Sends a command to the worklet and resolves with its ack value.
function send(msg, transfer = []) {
  const req = state.nextReq++;
  return new Promise((resolve, reject) => {
    state.pending.set(req, { resolve, reject });
    state.node.port.postMessage({ ...msg, req }, transfer);
  });
}

function checkSame(label, mirrorValue, workletValue) {
  if (mirrorValue !== workletValue) {
    throw new Error(`${label} diverged: mirror ${mirrorValue}, worklet ${workletValue}`);
  }
}

function session() {
  return JSON.parse(state.mirror.session_json());
}

function setEnabled(enabled) {
  for (const id of ["file", "add-track", "track-select", "asset-select", "clip-start", "add-clip",
    "play", "undo", "redo", "format", "export"]) {
    $(id).disabled = !enabled;
  }
}

async function start() {
  state.audio = new AudioContext();
  await init();
  await state.audio.audioWorklet.addModule("worklet.js");
  state.node = new AudioWorkletNode(state.audio, "tpt-preview", { outputChannelCount: [2] });
  state.node.connect(state.audio.destination);
  state.node.port.onmessage = onWorkletMessage;

  state.mirror = new Preview(state.audio.sampleRate, 128, 2);
  // Send the wasm bytes, not a WebAssembly.Module: the module did not arrive in the worklet.
  const wasmBytes = await (await fetch("pkg/tpt_av_audio_web_bg.wasm")).arrayBuffer();
  const ready = new Promise((resolve) => {
    state.readyResolve = resolve;
  });
  state.node.port.postMessage({ op: "init", bytes: wasmBytes, sampleRate: state.audio.sampleRate }, [wasmBytes]);
  await ready;

  setEnabled(true);
  setStatus(`Audio engine ready at ${state.audio.sampleRate} Hz. Load a WAV file to begin.`);
  refreshSelectors();
  draw();
}

function onWorkletMessage(event) {
  const msg = event.data;
  try {
    if (msg.op === "ready") {
      state.readyResolve?.();
    } else if (msg.op === "ack") {
      const pending = state.pending.get(msg.req);
      state.pending.delete(msg.req);
      pending?.resolve(msg.value);
    } else if (msg.op === "error") {
      const pending = state.pending.get(msg.req);
      state.pending.delete(msg.req);
      if (pending) pending.reject(new Error(msg.message));
      else fail(msg.message);
    } else if (msg.op === "position") {
      state.playhead = msg.frame;
      document.body.dataset.position = String(msg.frame);
      $("position").textContent = `${(msg.frame / state.audio.sampleRate).toFixed(2)} s`;
      draw();
    }
  } catch (error) {
    fail(error);
  }
}

async function loadFile(file) {
  const bytes = new Uint8Array(await file.arrayBuffer());
  let wav;
  try {
    wav = decode_wav(bytes);
  } catch (error) {
    throw new Error(`${file.name}: ${error}. Only WAV files can be previewed in the browser.`);
  }
  const samples = wav.samples();
  const sampleRate = wav.sample_rate;
  const channels = wav.channels;
  const mirrorId = state.mirror.add_asset(sampleRate, channels, samples);
  const copy = samples.slice();
  const workletId = await send({ op: "asset", sampleRate, channels, data: copy }, [copy.buffer]);
  checkSame("asset id", mirrorId, workletId);
  state.assets.set(mirrorId, { name: file.name, frames: samples.length / channels, sampleRate });
  state.waveforms.delete(mirrorId);
  setStatus(`Loaded ${file.name} (${(samples.length / channels / sampleRate).toFixed(2)} s, ${channels} ch, ${sampleRate} Hz).`);
  refreshSelectors();
  draw();
}

async function addTrack() {
  const mirrorId = state.mirror.add_track();
  const workletId = await send({ op: "track" });
  checkSame("track id", mirrorId, workletId);
  refreshSelectors();
  draw();
}

async function addClip() {
  const track = Number($("track-select").value);
  const asset = Number($("asset-select").value);
  const start = Math.max(0, Math.round(Number($("clip-start").value) || 0));
  const duration = Math.round(state.assets.get(asset).frames);
  const mirrorId = state.mirror.add_clip(track, asset, start, duration);
  const workletId = await send({ op: "clip", track, asset, start, duration });
  checkSame("clip id", mirrorId, workletId);
  draw();
}

async function moveClip(track, clip, to) {
  state.mirror.move_clip(track, clip, to);
  await send({ op: "move", track, clip, to });
  draw();
}

async function removeSelected() {
  if (!state.selected) return;
  const { track, clip } = state.selected;
  state.mirror.remove_clip(track, clip);
  await send({ op: "remove", track, clip });
  state.selected = null;
  draw();
}

async function undo() {
  const mirrorUndone = state.mirror.undo();
  checkSame("undo", mirrorUndone, await send({ op: "undo" }));
  state.selected = null;
  draw();
}

async function redo() {
  const mirrorRedone = state.mirror.redo();
  checkSame("redo", mirrorRedone, await send({ op: "redo" }));
  state.selected = null;
  draw();
}

async function togglePlay() {
  if (state.audio.state !== "running") await state.audio.resume();
  state.playing = !state.playing;
  $("play").textContent = state.playing ? "Stop" : "Play";
  await send({ op: "play", value: state.playing });
  if (state.playing) requestAnimationFrame(animate);
}

async function seekTo(frame) {
  state.mirror.seek(frame);
  await send({ op: "seek", frame });
  state.playhead = frame;
  document.body.dataset.position = String(frame);
  draw();
}

function exportFile() {
  const format = $("format").value;
  const bytes = state.mirror.export(format);
  const extension = format.startsWith("flac") ? "flac" : "wav";
  const url = URL.createObjectURL(new Blob([bytes], { type: extension === "wav" ? "audio/wav" : "audio/flac" }));
  const link = document.createElement("a");
  link.href = url;
  link.download = `mix.${extension}`;
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
  setStatus(`Exported mix.${extension} (${bytes.length} bytes).`);
}

function refreshSelectors() {
  const doc = session();
  const trackSelect = $("track-select");
  const assetSelect = $("asset-select");
  const keepTrack = trackSelect.value;
  trackSelect.replaceChildren(...doc.tracks.map((t) => new Option(t.name, String(t.id))));
  if ([...trackSelect.options].some((o) => o.value === keepTrack)) trackSelect.value = keepTrack;
  assetSelect.replaceChildren(...[...state.assets].map(([id, a]) => new Option(a.name, String(id))));
}

function framesPerPixel() {
  return state.audio.sampleRate / PX_PER_SECOND;
}

function waveformFor(asset, columns) {
  if (!state.waveforms.has(asset)) {
    state.waveforms.set(asset, state.mirror.waveform(asset, 400));
  }
  return state.waveforms.get(asset);
}

function draw() {
  if (!state.mirror) return;
  const doc = session();
  const fpp = framesPerPixel();
  const { width, height } = canvas;
  ctx2d.clearRect(0, 0, width, height);
  ctx2d.fillStyle = "#fff";
  ctx2d.fillRect(0, 0, width, height);

  ctx2d.fillStyle = "#6e6e73";
  ctx2d.font = "11px system-ui, sans-serif";
  for (let s = 0; s * PX_PER_SECOND < width; s++) {
    const x = s * PX_PER_SECOND;
    ctx2d.fillRect(x, RULER_HEIGHT - 6, 1, 6);
    ctx2d.fillText(`${s}s`, x + 3, RULER_HEIGHT - 8);
  }

  doc.tracks.forEach((track, row) => {
    const top = RULER_HEIGHT + row * TRACK_HEIGHT;
    ctx2d.strokeStyle = "#e5e5ea";
    ctx2d.beginPath();
    ctx2d.moveTo(0, top + TRACK_HEIGHT);
    ctx2d.lineTo(width, top + TRACK_HEIGHT);
    ctx2d.stroke();
    ctx2d.fillStyle = "#3a3a3c";
    ctx2d.fillText(track.name, 4, top + 12);

    for (const clip of track.clips) {
      const x = clip.start_frame / fpp;
      const w = Math.max(2, clip.duration_frames / fpp);
      const selected = state.selected && state.selected.track === track.id && state.selected.clip === clip.id;
      ctx2d.fillStyle = selected ? "#a8d1ff" : "#d6e8ff";
      ctx2d.fillRect(x, top + 4, w, TRACK_HEIGHT - 8);
      ctx2d.strokeStyle = selected ? "#0a84ff" : "#7aa9d8";
      ctx2d.strokeRect(x + 0.5, top + 4.5, w - 1, TRACK_HEIGHT - 9);

      const peaks = waveformFor(clip.asset_id);
      const columns = peaks.length / 2;
      ctx2d.strokeStyle = "#1d4f91";
      ctx2d.beginPath();
      const mid = top + TRACK_HEIGHT / 2;
      const half = (TRACK_HEIGHT - 12) / 2;
      for (let px = 0; px < w; px++) {
        const c = Math.min(columns - 1, Math.floor((px / w) * columns));
        ctx2d.moveTo(x + px + 0.5, mid - peaks[2 * c + 1] * half);
        ctx2d.lineTo(x + px + 0.5, mid - peaks[2 * c] * half);
      }
      ctx2d.stroke();
    }
  });

  const playheadX = state.playhead / fpp;
  ctx2d.fillStyle = "#ff3b30";
  ctx2d.fillRect(playheadX, 0, 1.5, height);
}

// Hit-tests the canvas with the same geometry draw() uses.
function clipAt(x, y) {
  const doc = session();
  const fpp = framesPerPixel();
  const row = Math.floor((y - RULER_HEIGHT) / TRACK_HEIGHT);
  const track = doc.tracks[row];
  if (!track || y < RULER_HEIGHT) return null;
  for (const clip of track.clips) {
    const left = clip.start_frame / fpp;
    const right = left + Math.max(2, clip.duration_frames / fpp);
    if (x >= left && x <= right) return { track: track.id, clip, startFrame: clip.start_frame };
  }
  return null;
}

function pointerPosition(event) {
  const rect = canvas.getBoundingClientRect();
  const scaleX = canvas.width / rect.width;
  const scaleY = canvas.height / rect.height;
  return { x: (event.clientX - rect.left) * scaleX, y: (event.clientY - rect.top) * scaleY };
}

canvas.addEventListener("pointerdown", (event) => {
  const { x, y } = pointerPosition(event);
  canvas.focus();
  if (y < RULER_HEIGHT) {
    seekTo(Math.round(x * framesPerPixel())).catch(fail);
    return;
  }
  const hit = clipAt(x, y);
  state.selected = hit ? { track: hit.track, clip: hit.clip.id } : null;
  if (hit) {
    state.drag = { ...hit, startX: x, moved: false };
    canvas.setPointerCapture(event.pointerId);
  }
  draw();
});

canvas.addEventListener("pointermove", (event) => {
  if (!state.drag) return;
  const { x } = pointerPosition(event);
  if (Math.abs(x - state.drag.startX) > 2) state.drag.moved = true;
});

canvas.addEventListener("pointerup", (event) => {
  const drag = state.drag;
  state.drag = null;
  if (!drag || !drag.moved) return;
  const { x } = pointerPosition(event);
  const delta = Math.round((x - drag.startX) * framesPerPixel());
  const to = Math.max(0, drag.startFrame + delta);
  if (to !== drag.startFrame) {
    moveClip(drag.track, drag.clip.id, to).catch(fail);
  }
});

window.addEventListener("keydown", (event) => {
  const mod = event.ctrlKey || event.metaKey;
  if (mod && event.key.toLowerCase() === "z" && !event.shiftKey) {
    event.preventDefault();
    undo().catch(fail);
  } else if (mod && (event.key.toLowerCase() === "y" || (event.shiftKey && event.key.toLowerCase() === "z"))) {
    event.preventDefault();
    redo().catch(fail);
  } else if ((event.key === "Delete" || event.key === "Backspace") && document.activeElement === canvas) {
    removeSelected().catch(fail);
  }
});

function animate() {
  if (!state.playing) return;
  draw();
  requestAnimationFrame(animate);
}

$("file").addEventListener("change", (event) => {
  const file = event.target.files[0];
  if (file) loadFile(file).catch(fail);
  event.target.value = "";
});
$("add-track").addEventListener("click", () => addTrack().catch(fail));
$("add-clip").addEventListener("click", () => addClip().catch(fail));
$("play").addEventListener("click", () => togglePlay().catch(fail));
$("undo").addEventListener("click", () => undo().catch(fail));
$("redo").addEventListener("click", () => redo().catch(fail));
$("export").addEventListener("click", () => { try { exportFile(); } catch (e) { fail(e); } });

// Test hook: the session as the mirror sees it.
window.tpt = { session: () => state.mirror?.session_json() ?? "null" };

// Browsers keep an AudioContext suspended unless it is created or resumed
// inside a user gesture, so the engine starts on this click.
setEnabled(false);
$("start").disabled = false;
$("start").addEventListener("click", () => {
  $("start").disabled = true;
  start().then(() => { $("start").hidden = true; }).catch((e) => { $("start").disabled = false; fail(e); });
});
