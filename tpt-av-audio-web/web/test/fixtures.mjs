// Builds small WAV files in memory so the tests need no binary fixtures.
export function makeWav({ sampleRate = 48000, channels = 1, frames = 480, bits = 16, float = false, value = 0.5 }) {
  const bytesPerSample = bits / 8;
  const dataLen = frames * channels * bytesPerSample;
  const buf = new ArrayBuffer(44 + dataLen);
  const v = new DataView(buf);
  const ascii = (off, s) => [...s].forEach((c, i) => v.setUint8(off + i, c.charCodeAt(0)));
  ascii(0, "RIFF");
  v.setUint32(4, 36 + dataLen, true);
  ascii(8, "WAVE");
  ascii(12, "fmt ");
  v.setUint32(16, 16, true);
  v.setUint16(20, float ? 3 : 1, true);
  v.setUint16(22, channels, true);
  v.setUint32(24, sampleRate, true);
  v.setUint32(28, sampleRate * channels * bytesPerSample, true);
  v.setUint16(32, channels * bytesPerSample, true);
  v.setUint16(34, bits, true);
  ascii(36, "data");
  v.setUint32(40, dataLen, true);
  let off = 44;
  for (let i = 0; i < frames * channels; i++) {
    if (float) {
      v.setFloat32(off, value, true);
    } else {
      v.setInt16(off, Math.round(value * 32767), true);
    }
    off += bytesPerSample;
  }
  return new Uint8Array(buf);
}
