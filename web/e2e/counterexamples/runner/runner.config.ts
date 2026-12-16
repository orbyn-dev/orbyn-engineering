import { defineConfig } from "@playwright/test";
import { resolve } from "node:path";

// The standalone browser runner's own config: one spec, no global setup, no web server. The spec
// starts the real service itself and writes the RunnerResponse to the file the wrapper named.
// Artifacts go in their own folder under web/test-results: Playwright clears its output directory
// at the start of every nested run, so the default web/test-results would wipe the outer real
// spec's evidence and trace (and break its teardown) each time a schedule runs.
const timeoutMs = Number(process.env.COUNTEREXAMPLE_TIMEOUT_MS ?? 20000);

export default defineConfig({
  testDir: ".",
  testMatch: /runner\.counterexamples\.ts$/,
  outputDir: resolve(import.meta.dirname, "../../../test-results/counterexamples-runner"),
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
