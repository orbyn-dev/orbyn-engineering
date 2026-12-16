import { defineConfig } from "@playwright/test";

// The standalone browser runner's own config: one spec, no global setup, no web server. The spec
// starts the real service itself and writes the RunnerResponse to the file the wrapper named.
const timeoutMs = Number(process.env.COUNTEREXAMPLE_TIMEOUT_MS ?? 20000);

export default defineConfig({
  testDir: ".",
  testMatch: /runner\.counterexamples\.ts$/,
  timeout: timeoutMs + 30000,
  workers: 1,
  fullyParallel: false,
  reporter: "line",
  projects: [{ name: "chromium" }],
  use: {
    headless: true,
    viewport: { width: 1280, height: 900 },
    launchOptions: { args: ["--in-process-gpu", ...(process.platform === "linux" ? ["--no-sandbox"] : [])] },
  },
});
