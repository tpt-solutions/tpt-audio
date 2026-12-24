// The AudioWorklet half of the preview. It owns a Preview and renders one
// 128-frame quantum per process() call. Commands arrive over the port. Each
// one is answered with an ack, so the main thread can check that its mirror
// minted the same ids.
import "./polyfill.js";
import { initSync, Preview } from "./pkg/tpt_av_audio_web.js";

const QUANTUM = 128;
const POSITION_EVERY_QUANTA = 32;

class PreviewProcessor extends AudioWorkletProcessor {
  constructor() {
    super();
    this.preview = null;
    this.memory = null;
    this.view = null;
    this.playing = false;
    this.quanta = 0;
    this.port.onmessage = (event) => this.handle(event.data);
  }

  handle(msg) {
    try {
      switch (msg.op) {
        case "init": {
          const exports = initSync({ module: new Uint8Array(msg.bytes) });
          this.memory = exports.memory;
          this.preview = new Preview(msg.sampleRate, QUANTUM, 2);
          this.port.postMessage({ op: "ready" });
          return;
        }
        case "asset":
          return this.ack(msg, this.preview.add_asset(msg.sampleRate, msg.channels, msg.data));
        case "track":
          return this.ack(msg, this.preview.add_track());
        case "clip":
          return this.ack(msg, this.preview.add_clip(msg.track, msg.asset, msg.start, msg.duration));
        case "move":
          this.preview.move_clip(msg.track, msg.clip, msg.to);
          return this.ack(msg, null);
        case "remove":
          this.preview.remove_clip(msg.track, msg.clip);
          return this.ack(msg, null);
        case "undo":
          return this.ack(msg, this.preview.undo());
        case "redo":
          return this.ack(msg, this.preview.redo());
        case "seek":
          this.preview.seek(msg.frame);
          return this.ack(msg, null);
        case "play":
          this.playing = msg.value;
          return this.ack(msg, null);
        default:
          throw new Error(`unknown op ${msg.op}`);
      }
    } catch (error) {
      this.port.postMessage({ op: "error", req: msg.req, message: String(error) });
    }
  }

  ack(msg, value) {
    this.port.postMessage({ op: "ack", req: msg.req, value: value ?? null });
  }

  process(_inputs, outputs) {
    const out = outputs[0];
    if (!this.preview || !this.playing) {
      for (const channel of out) channel.fill(0);
      return true;
    }
    try {
      this.preview.render();
    } catch (error) {
      this.playing = false;
      this.port.postMessage({ op: "error", req: -1, message: String(error) });
      for (const channel of out) channel.fill(0);
      return true;
    }
    // Recreate the view only if wasm memory has grown; growth detaches the old buffer.
    if (!this.view || this.view.buffer !== this.memory.buffer) {
      this.view = new Float32Array(this.memory.buffer, this.preview.output_ptr(), this.preview.output_len());
    }
    const channels = out.length;
    const frames = out[0].length;
    for (let i = 0; i < frames; i++) {
      for (let c = 0; c < channels; c++) {
        out[c][i] = this.view[i * channels + c];
      }
    }
    if (++this.quanta % POSITION_EVERY_QUANTA === 0) {
      this.port.postMessage({ op: "position", frame: this.preview.position() });
    }
    return true;
  }
}

registerProcessor("tpt-preview", PreviewProcessor);
