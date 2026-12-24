// One headless-browser smoke test: start audio, load a WAV, build a timeline,
// play, check the playhead moves, and check that exports download.
import { test, expect } from "@playwright/test";
import { makeWav } from "./fixtures.mjs";

test("load, arrange, play and export", async ({ page }) => {
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));

  await page.goto("/index.html");
  await page.locator("#start").click();
  await expect(page.locator("#status")).toContainText("Audio engine ready");

  await page.locator("#file").setInputFiles({
    name: "tone.wav",
    mimeType: "audio/wav",
    buffer: Buffer.from(makeWav({ sampleRate: 48000, channels: 2, frames: 96000, value: 0.4 })),
  });
  await expect(page.locator("#status")).toContainText("Loaded tone.wav");

  await page.locator("#add-track").click();
  await page.locator("#add-clip").click();
  await expect.poll(async () => {
    const doc = JSON.parse(await page.evaluate(() => window.tpt.session()));
    return doc.tracks[0]?.clips.length ?? 0;
  }).toBe(1);

  await page.locator("#play").click();
  await expect.poll(() => page.evaluate(() => Number(document.body.dataset.position)))
    .toBeGreaterThan(0);

  await page.locator("#format").selectOption("pcm16");
  const [download] = await Promise.all([
    page.waitForEvent("download"),
    page.locator("#export").click(),
  ]);
  const fs = await import("node:fs/promises");
  const head = (await fs.readFile(await download.path())).subarray(0, 4).toString("ascii");
  expect(head).toBe("RIFF");

  expect(errors).toEqual([]);
});
