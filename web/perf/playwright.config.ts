import { defineConfig, devices } from "@playwright/test";

process.env.PLAYWRIGHT_BROWSERS_PATH ??= "0";

/** Maintainer benchmark for the Kernel pilot: release service + production UI, one candidate per run. */
export default defineConfig({
  testDir: ".",
  testMatch: /kernel-perf\.spec\.ts$/,
  timeout: 3_600_000,
  workers: 1,
  expect: { timeout: 20_000 },
  fullyParallel: false,
  use: { ...devices["Desktop Chrome"], actionTimeout: 20_000, headless: true, launchOptions: { args: ["--in-process-gpu"] } },
});
