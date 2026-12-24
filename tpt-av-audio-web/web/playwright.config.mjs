import { defineConfig, devices } from "@playwright/test";

export default defineConfig({
  testDir: "test",
  testMatch: /e2e\.spec\.mjs/,
  timeout: 60_000,
  use: {
    baseURL: "http://127.0.0.1:8080",
    acceptDownloads: true,
  },
  projects: [
    {
      name: "chromium",
      use: {
        ...devices["Desktop Chrome"],
        launchOptions: { args: ["--autoplay-policy=no-user-gesture-required"] },
      },
    },
  ],
  webServer: {
    command: "node serve.mjs",
    url: "http://127.0.0.1:8080/index.html",
    reuseExistingServer: true,
  },
});
