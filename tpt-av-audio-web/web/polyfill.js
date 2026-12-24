// Loaded before the wasm glue inside the AudioWorklet. The glue constructs
// TextEncoder and TextDecoder at load time, and some worklet scopes do not
// provide them. The worklet's API passes no strings, so stubs are enough.
// Keep this module imported first.
if (typeof globalThis.TextDecoder === "undefined") {
  globalThis.TextDecoder = class {
    decode() {
      return "";
    }
  };
}
if (typeof globalThis.TextEncoder === "undefined") {
  globalThis.TextEncoder = class {
    encode() {
      return new Uint8Array(0);
    }
  };
}
