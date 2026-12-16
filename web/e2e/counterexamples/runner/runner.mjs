#!/usr/bin/env node
/* global process */
// Orbyn Counterexamples browser runner.
//
// A person-configured, out-of-process runner for the Counterexamples capability. It speaks one
// bounded JSON request/response over stdio (see docs/counterexamples.md):
//   --capabilities  prints RunnerCapabilities JSON and exits
//   otherwise       reads one RunnerRequest JSON from stdin and prints RunnerResponse JSON
//
// The browser work runs inside the repository's verified Playwright harness (a single spec run),
// so it uses the same real orbynd + stand-in forge + frame observer as the Phase 1 proof. It never
// reads scenario text as a command: only the allowlisted fixture, items, steps and holds cross.
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { homedir, tmpdir, userInfo } from "node:os";
import { dirname, join, resolve } from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const WEB = resolve(HERE, "../../..");
const NAME = "orbyn-browser-runner";
const VERSION = "0.1.0";
const FIXTURES = [
  { fixture: "reviewsSwitchIdentity", version: "1", digest: "18374e65d693c93ddc12b80305a3aeaaa7b76b80e1fb0949a0cb9a169f201bb6" },
  // Code-owned calibration fixture: the hand-authored broken Reviews page (not a production app).
  { fixture: "reviewsSwitchIdentityFixture", version: "1", digest: "e09a5af287802e6207365cbae5e22db918de42a7ae9006ec3ae83d05dcae79ea" },
];
const DIGEST_FILES = [
  "runner.mjs",
  "runner.counterexamples.ts",
  "runner-entry.ts",
  "runner.config.ts",
  "../../real/counterexamples/observer.ts",
  "../../real/counterexamples/fixtures.ts",
  "../../real/service.ts",
];

function runnerDigest() {
  const hash = createHash("sha256");
  for (const file of DIGEST_FILES) hash.update(readFileSync(resolve(HERE, file)));
  hash.update(NAME + "@" + VERSION);
  return hash.digest("hex");
}

const capabilities = {
  name: NAME,
  version: VERSION,
  digest: runnerDigest(),
  fixtures: FIXTURES,
  maxSchedules: 8,
  budgetMs: 120000,
  // Four-version comparisons (base/A/B/combined) need per-variant builds; this runner observes
  // only the current tree, so the core refuses to start a comparison through it.
  supportsVariants: false,
};

if (process.argv.includes("--capabilities")) {
  process.stdout.write(JSON.stringify(capabilities));
  process.exit(0);
}

// The core sends one RunnerRequest JSON on stdin (the wrapper adds nothing around it).
let request = null;
try {
  request = JSON.parse(readFileSync(0, "utf8"));
} catch {
  // Not a JSON request: the guard below answers a protocol failure.
}
const fixtureDigest = FIXTURES.find((one) => one.fixture === request?.fixture)?.digest ?? "";
const runner = { name: NAME, version: VERSION, digest: capabilities.digest };
function failure(error) {
  return {
    ok: false,
    runner,
    fixture: request?.fixture ?? "reviewsSwitchIdentity",
    fixtureDigest,
    error: String(error).replace(/\s+/g, " ").trim().slice(0, 600),
    completed: false,
    samples: [],
    durationMs: 0,
  };
}
function answer(response) {
  process.stdout.write(JSON.stringify(response));
  process.exit(0);
}
if (!request || !FIXTURES.some((one) => one.fixture === request.fixture)) {
  answer(failure("The runner cannot observe this fixture."));
}
const timeoutMs = Number.isFinite(request.timeoutMs) && request.timeoutMs > 0 ? request.timeoutMs : 20000;
const dir = mkdtempSync(join(tmpdir(), "orbyn-counterexample-runner-"));
const requestFile = join(dir, "request.json");
const responseFile = join(dir, "response.json");
writeFileSync(requestFile, JSON.stringify({ request, runner }));
const cli = resolve(WEB, "node_modules/@playwright/test/cli.js");
const config = resolve(HERE, "runner.config.ts");
const spec = resolve(HERE, "runner.counterexamples.ts");
const started = Date.now();
// The browser shell needs the harness's unpacked NSS/NSPR libraries on Linux boxes without them
// (the same directory output/real-spec-remote.sh puts on LD_LIBRARY_PATH); the service's child
// environment is scrubbed, so the runner adds it explicitly when it exists.
// The service starts the runner with a temporary HOME, so the login home from the user database
// is checked as well as HOME.
const homes = [process.env.HOME, userInfo().homedir, homedir()].filter(Boolean);
const pwlibs =
  homes
    .map((home) => resolve(home, "orbyn-pwlibs/root/usr/lib/x86_64-linux-gnu"))
    .find((dir) => existsSync(dir)) ?? "";
const testEnv = { ...process.env };
if (process.platform === "linux" && pwlibs) {
  testEnv.LD_LIBRARY_PATH = [process.env.LD_LIBRARY_PATH, pwlibs].filter(Boolean).join(":");
}
const result = spawnSync(process.execPath, [cli, "test", "--config", config, spec], {
  cwd: WEB,
  env: {
    ...testEnv,
    PLAYWRIGHT_BROWSERS_PATH: "0",
    COUNTEREXAMPLE_REQUEST_FILE: requestFile,
    COUNTEREXAMPLE_RESPONSE_FILE: responseFile,
    COUNTEREXAMPLE_TIMEOUT_MS: String(timeoutMs),
  },
  encoding: "utf8",
  timeout: timeoutMs + 45000,
  maxBuffer: 32 * 1024 * 1024,
});
let response = null;
if (existsSync(responseFile)) {
  try {
    response = JSON.parse(readFileSync(responseFile, "utf8"));
  } catch {
    response = null;
  }
}
if (!response) {
  const detail = `${result.stderr ?? ""} ${result.stdout ?? ""}`.trim().slice(-400);
  const why = result.error ? result.error.message : `exit ${result.status ?? "timeout"}`;
  response = failure(`The browser runner did not answer (${why}). ${detail}`);
  response.durationMs = Date.now() - started;
}
rmSync(dir, { recursive: true, force: true });
answer(response);
