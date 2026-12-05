import { defineConfig, devices } from "@playwright/test";

// Playwright's own headless shell from node_modules, never an installed browser.
process.env.PLAYWRIGHT_BROWSERS_PATH ??= "0";

// The dev server's port. Two runs on one machine (the box) each pass their own with ORBYN_E2E_PORT; the default is unchanged.
const PORT = Number(process.env.ORBYN_E2E_PORT) || 5274;

/** Runs against the dev server's deterministic mock API; `e2e/real` starts the real service. */
export default defineConfig({
  testDir: "./e2e",
  // Builds the production UI once per run for the real specs (e2e/global-setup.ts).
  globalSetup: "./e2e/global-setup.ts",
  // Needs the production build and half an hour; `playwright.perf.config.ts` runs it on purpose.
  testIgnore: /perf-baseline/,
  timeout: 30_000,
  // Twice the shell's 4 s refresh, so a row that arrives by polling never races the wait.
  expect: { timeout: 10_000 },
  fullyParallel: false,
  workers: 1,
  // WebKit is the engine of the macOS app's web view. It is opt-in (ORBYN_E2E_WEBKIT=1) and runs only the specs that name it,
  // because CI installs the Chromium shell alone.
  projects: [
    { name: "chromium" },
    ...(process.env.ORBYN_E2E_WEBKIT ? [{ name: "webkit", testMatch: /reading-layout\.spec\.ts/, use: { ...devices["Desktop Safari"] } }] : []),
  ],
  use: {
    baseURL: `http://localhost:${PORT}`,
    ...devices["Desktop Chrome"],
    headless: true,
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
    launchOptions: { args: ["--in-process-gpu"] },
  },
  webServer: {
    command: `npx vite --port ${PORT} --strictPort --bypass-lock`,
    url: `http://localhost:${PORT}`,
    reuseExistingServer: false,
  },
});
