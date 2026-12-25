#!/usr/bin/env node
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
//
// Variant builds (base/A/B/combined) are person-configured with `--variants <path>`; see
// docs/counterexamples.md. Without a valid variant map this runner observes only the current
// tree and advertises supportsVariants:false, so the core refuses comparisons through it.
import { spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdtempSync, readFileSync, readdirSync, realpathSync, writeFileSync } from "node:fs";
import { homedir, tmpdir, userInfo } from "node:os";
import { dirname, join, relative, resolve, sep } from "node:path";
import process from "node:process";
import { clearTimeout, setTimeout } from "node:timers";
import { fileURLToPath } from "node:url";
import { createProcessTree, removeTempDirectory } from "./runner-process.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const WEB = resolve(HERE, "../../..");
const NAME = "orbyn-browser-runner";
const VERSION = "0.2.0";
const SLOTS = ["base", "a", "b", "combined"];
const ALL_FIXTURES = [
  { fixture: "reviewsSwitchIdentity", version: "1", digest: "18374e65d693c93ddc12b80305a3aeaaa7b76b80e1fb0949a0cb9a169f201bb6" },
  { fixture: "issuesSwitchIdentity", version: "1", digest: "20afcb4564fb99d156a386dab89973fa74000ad32beef061637f70b715a110f6" },
  // Code-owned calibration fixture: the hand-authored broken Reviews page (not a production app).
  { fixture: "reviewsSwitchIdentityFixture", version: "1", digest: "e09a5af287802e6207365cbae5e22db918de42a7ae9006ec3ae83d05dcae79ea" },
  // Code-owned P6 fixture pages: Inbox -> Chat draft preservation and Chief model/effort inheritance.
  { fixture: "inboxDraftPreservation", version: "1", digest: "b29c7d656f7e27cbe055133205f203a2d69c4fb05ecc50802ca5b4444ec9695c" },
  { fixture: "chiefModelInheritance", version: "1", digest: "2309e72f689d350b316316f832a3a3c78198a4a19da433028f15ac8a0acc3b87" },
];
const DIGEST_FILES = [
  "runner.mjs",
  "runner-process.mjs",
  "runner.counterexamples.ts",
  "runner-entry.ts",
  "runner-surfaces.ts",
  "runner.config.ts",
  "../../real/counterexamples/observer.ts",
  "../../real/counterexamples/fixtures.ts",
  // The hand-authored fixture pages are part of the observed page, so editing them changes the
  // runner identity; the code-owned fixture name/format digest stays as declared in FIXTURES.
  "../../real/counterexamples/fixtures/reviews.html",
  "../../real/counterexamples/fixtures/issues.html",
  "../../real/counterexamples/fixtures/inbox-draft.html",
  "../../real/counterexamples/fixtures/chief-inherit.html",
  "../../real/counterexamples/fixtures/empty.html",
  "../../real/service.ts",
];

function argValue(flag) {
  const at = process.argv.indexOf(flag);
  return at > 1 && at + 1 < process.argv.length ? process.argv[at + 1] : null;
}

function sha256(data) {
  return createHash("sha256").update(data).digest("hex");
}

function fileDigest(path) {
  return sha256(readFileSync(path));
}

function directoryDigest(dir) {
  const hash = createHash("sha256");
  const walk = (current) => {
    for (const entry of readdirSync(current, { withFileTypes: true }).sort((left, right) => left.name.localeCompare(right.name))) {
      const full = join(current, entry.name);
      if (entry.isDirectory()) walk(full);
      else if (entry.isFile()) {
        hash.update(relative(dir, full).split(sep).join("/"));
        hash.update(readFileSync(full));
      }
    }
  };
  walk(dir);
  return hash.digest("hex");
}

function git(root, args) {
  const run = spawnSync("git", ["-C", root, ...args], { encoding: "utf8" });
  return run.status === 0 ? run.stdout.trim() : null;
}

function treeState(root) {
  if (!existsSync(root)) return null;
  const commit = git(root, ["rev-parse", "HEAD"]);
  const tree = git(root, ["rev-parse", "HEAD^{tree}"]);
  const status = git(root, ["status", "--porcelain"]);
  if (!commit || !tree || status === null) return null;
  return { commit, tree, treeDigest: sha256(`tree:${tree}\nstatus:${status}`), clean: status === "" };
}

function buildStamp(ui) {
  try {
    return JSON.parse(readFileSync(join(ui, ".counterexample-build.json"), "utf8"));
  } catch {
    return null;
  }
}

const validBuilder = (builder) =>
  typeof builder === "string" && builder.trim().length > 0 && builder.length <= 200 &&
  ![...builder].some((char) => char.charCodeAt(0) < 0x20 || char.charCodeAt(0) === 0x7f);

function stampProblem(stamp, state) {
  if (!stamp || typeof stamp !== "object") return "missing";
  if (!validBuilder(stamp.builder)) return "builder";
  if (stamp.treeDigest !== state.treeDigest || stamp.tree !== state.tree || stamp.commit !== state.commit) return "mismatch";
  return null;
}

function loadVariants() {
  const variantsPath = argValue("--variants");
  if (!variantsPath) return { targets: null, digest: "no-variants", error: null };
  let raw;
  try {
    raw = readFileSync(variantsPath, "utf8");
  } catch {
    return { targets: null, digest: "no-variants", error: "The variant configuration could not be read." };
  }
  const digest = sha256(raw);
  try {
    const config = JSON.parse(raw);
    const targets = {};
    for (const slot of SLOTS) {
      const entry = config?.[slot];
      if (!entry || typeof entry !== "object") throw new Error(`missing ${slot}`);
      if (typeof entry.root !== "string" || typeof entry.orbynd !== "string" || typeof entry.ui !== "string") {
        throw new Error(`incomplete ${slot}`);
      }
      const root = resolve(entry.root);
      const workspace = realpathSync(root);
      const binary = resolve(entry.orbynd);
      const ui = resolve(entry.ui);
      const state = treeState(root);
      if (!state) throw new Error(`unreadable tree for ${slot}`);
      if (!state.clean) throw new Error(`dirty tree for ${slot}`);
      if (!existsSync(binary)) throw new Error(`missing binary for ${slot}`);
      if (!existsSync(join(ui, "index.html"))) throw new Error(`missing built UI for ${slot}`);
      const stamp = buildStamp(ui);
      const problem = stampProblem(stamp, state);
      if (problem === "missing") throw new Error(`missing build stamp for ${slot}`);
      if (problem === "builder") throw new Error(`missing builder in the build stamp for ${slot}`);
      if (problem === "mismatch") throw new Error(`build does not match tree for ${slot}`);
      if (entry.commit !== undefined) {
        if (typeof entry.commit !== "string" || entry.commit.trim() !== state.commit) {
          throw new Error(`commit does not match the tree for ${slot}`);
        }
      }
      targets[slot] = { slot, root, workspace, binary, ui, commit: state.commit, tree: state.tree, treeDigest: state.treeDigest };
    }
    if (new Set(SLOTS.map((slot) => targets[slot].workspace)).size !== SLOTS.length) {
      throw new Error("variant checkouts must be distinct physical workspaces");
    }
    if (new Set(SLOTS.map((slot) => targets[slot].commit)).size !== SLOTS.length) {
      throw new Error("base, A, B and combined must be distinct commits");
    }
    if (new Set(SLOTS.map((slot) => targets[slot].treeDigest)).size !== SLOTS.length) {
      throw new Error("base, A, B and combined must be distinct trees");
    }
    return { targets, digest, error: null };
  } catch (error) {
    return { targets: null, digest, error: String(error?.message ?? error) };
  }
}

const variants = loadVariants();
// A variant-aware runner cannot attest the single static calibration page as four trees, so it
// does not advertise that fixture; a comparison on it is refused by the core before any run.
const STATIC_FIXTURES = new Set(["reviewsSwitchIdentityFixture", "inboxDraftPreservation", "chiefModelInheritance"]);
const FIXTURES =
  variants.targets !== null
    ? ALL_FIXTURES.filter((one) => !STATIC_FIXTURES.has(one.fixture))
    : ALL_FIXTURES;

function runnerDigest() {
  const hash = createHash("sha256");
  for (const file of DIGEST_FILES) hash.update(readFileSync(resolve(HERE, file)));
  hash.update(NAME + "@" + VERSION);
  hash.update(variants.digest);
  return hash.digest("hex");
}

const capabilities = {
  name: NAME,
  version: VERSION,
  digest: runnerDigest(),
  fixtures: FIXTURES,
  maxSchedules: 8,
  budgetMs: 120000,
  supportsVariants: variants.targets !== null,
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
async function answer(response) {
  await new Promise((resolve) => {
    process.stdout.write(JSON.stringify(response), () => resolve());
  });
  process.exit(0);
}
if (!request || !FIXTURES.some((one) => one.fixture === request.fixture)) {
  await answer(failure("The runner cannot observe this fixture."));
}

function inspectVariant(slot, variant) {
  const target = variants.targets?.[slot];
  if (!target) {
    const why = variants.error ? ` (${variants.error})` : "";
    return { error: `This runner has no valid variant builds configured${why}.` };
  }
  const state = treeState(target.root);
  if (!state) return { error: "The candidate tree could not be inspected." };
  if (!state.clean) return { error: "The runner observed a dirty candidate tree." };
  if (state.commit !== target.commit || state.treeDigest !== target.treeDigest) {
    return { error: "The candidate tree changed after it was configured." };
  }
  const stamp = buildStamp(target.ui);
  const problem = stampProblem(stamp, state);
  if (problem === "missing") return { error: "The candidate build is missing its stamp." };
  if (problem === "builder") return { error: "The candidate build stamp is missing its builder." };
  if (problem === "mismatch") {
    return { error: "The candidate build does not match its current tree." };
  }
  let workspace;
  try {
    workspace = realpathSync(target.root);
  } catch {
    return { error: "The candidate workspace could not be resolved." };
  }
  if (!workspace || workspace !== target.workspace) {
    return { error: "The candidate workspace no longer matches the configured checkout." };
  }
  let binaryDigest;
  let uiDigest;
  try {
    binaryDigest = fileDigest(target.binary);
    uiDigest = directoryDigest(target.ui);
  } catch {
    return { error: "The candidate build could not be read." };
  }
  const expected =
    slot === "base" ? variant?.baseRevision : slot === "a" ? variant?.a?.revision : slot === "b" ? variant?.b?.revision : undefined;
  if (typeof expected === "string" && expected.trim() && expected !== "runner" && expected !== "unknown") {
    const wanted = expected.trim();
    if (!(state.commit === wanted || (wanted.length >= 7 && state.commit.startsWith(wanted)))) {
      return { error: "The observed candidate tree does not match the frozen revision." };
    }
  }
  return {
    tree: {
      commit: state.commit,
      tree: state.tree,
      treeDigest: state.treeDigest,
      clean: true,
      workspace,
      binaryDigest,
      uiDigest,
      buildStamp: { builder: stamp.builder, treeDigest: stamp.treeDigest, tree: stamp.tree, commit: stamp.commit },
    },
    target,
  };
}

const timeoutMs = Number.isFinite(request.timeoutMs) && request.timeoutMs > 0 ? request.timeoutMs : 20000;
let variant = null;
let variantTarget = null;
if (request.variant) {
  const slot = request.variant.slot;
  if (!SLOTS.includes(slot)) await answer(failure("The runner cannot observe this variant slot."));
  const inspected = inspectVariant(slot, request.variant);
  if (inspected.error) await answer(failure(inspected.error));
  variant = inspected.tree;
  variantTarget = {
    slot,
    root: inspected.target.root,
    binary: inspected.target.binary,
    ui: inspected.target.ui,
  };
}
let tempDir = null;
let browserTree = null;
let shuttingDown = false;

function killBrowserTree(signal) {
  browserTree?.signal(signal);
}

async function cleanupTemp() {
  if (!tempDir) return true;
  const dir = tempDir;
  if (await removeTempDirectory(dir)) tempDir = null;
  return tempDir === null;
}

async function shutdown(code) {
  if (shuttingDown) return;
  shuttingDown = true;
  killBrowserTree("SIGTERM");
  // Give the nested Playwright group a brief moment to stop, then force the rest, remove the
  // temp folder with retries and leave.
  await new Promise((resolveWait) => setTimeout(resolveWait, 150));
  killBrowserTree("SIGKILL");
  browserTree?.stop();
  browserTree = null;
  await cleanupTemp();
  process.exit(code);
}

for (const signal of ["SIGINT", "SIGTERM", "SIGHUP", "SIGBREAK"]) {
  try {
    process.on(signal, () => shutdown(1));
  } catch {
    // Some signals do not exist on every platform.
  }
}

function runBrowser(cli, config, spec, env, timeout) {
  return new Promise((resolvePromise) => {
    let settled = false;
    let hardKill = null;
    let timer = null;
    const finish = (result) => {
      if (settled) return;
      settled = true;
      if (timer) clearTimeout(timer);
      if (hardKill) clearTimeout(hardKill);
      // The Playwright leader can exit before a detached Chromium child; end every tracked
      // process and group before forgetting it.
      killBrowserTree("SIGKILL");
      browserTree?.stop();
      browserTree = null;
      resolvePromise(result);
    };
    const child = spawn(process.execPath, [cli, "test", "--config", config, spec], {
      cwd: WEB,
      env,
      detached: process.platform !== "win32",
      windowsHide: true,
      stdio: ["ignore", "pipe", "pipe"],
    });
    browserTree = child.pid ? createProcessTree(child.pid) : null;
    let stdout = "";
    let stderr = "";
    let timedOut = false;
    const maxBuffer = 32 * 1024 * 1024;
    child.stdout.setEncoding("utf8");
    child.stderr.setEncoding("utf8");
    child.stdout.on("data", (chunk) => {
      if (stdout.length < maxBuffer) stdout += chunk;
    });
    child.stderr.on("data", (chunk) => {
      if (stderr.length < maxBuffer) stderr += chunk;
    });
    timer = setTimeout(() => {
      timedOut = true;
      killBrowserTree("SIGTERM");
      hardKill = setTimeout(() => killBrowserTree("SIGKILL"), 2500);
    }, timeout);
    child.on("error", (error) => {
      finish({ status: null, signal: null, stdout, stderr, error, timedOut });
    });
    child.on("close", (code, signal) => {
      finish({ status: code, signal, stdout, stderr, error: null, timedOut });
    });
  });
}

let response = null;
const started = Date.now();
try {
  const tempRoot = process.env.ORBYN_COUNTEREXAMPLE_TEMP_ROOT;
  tempDir = tempRoot
    ? mkdtempSync(join(tempRoot, "run-"))
    : mkdtempSync(join(tmpdir(), "orbyn-counterexample-runner-"));
  const dir = tempDir;
  const requestFile = join(dir, "request.json");
  const responseFile = join(dir, "response.json");
  writeFileSync(requestFile, JSON.stringify({ request, runner, ...(variantTarget ? { variantTarget } : {}) }));
  const cli = resolve(WEB, "node_modules/@playwright/test/cli.js");
  const config = resolve(HERE, "runner.config.ts");
  const spec = resolve(HERE, "runner.counterexamples.ts");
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
  const result = await runBrowser(
    cli,
    config,
    spec,
    {
      ...testEnv,
      PLAYWRIGHT_BROWSERS_PATH: "0",
      COUNTEREXAMPLE_REQUEST_FILE: requestFile,
      COUNTEREXAMPLE_RESPONSE_FILE: responseFile,
      COUNTEREXAMPLE_TIMEOUT_MS: String(timeoutMs),
    },
    timeoutMs + 45000,
  );
  if (existsSync(responseFile)) {
    try {
      response = JSON.parse(readFileSync(responseFile, "utf8"));
    } catch {
      response = null;
    }
  }
  if (!response) {
    const detail = `${result.stderr ?? ""} ${result.stdout ?? ""}`.trim().slice(-400);
    const why = result.error
      ? result.error.message
      : result.timedOut
        ? "timeout"
        : result.signal
          ? `signal ${result.signal}`
          : `exit ${result.status ?? "unknown"}`;
    response = failure(`The browser runner did not answer (${why}). ${detail}`);
    response.durationMs = Date.now() - started;
  }
  if (variant) {
    const after = inspectVariant(request.variant.slot, request.variant);
    if (after.error) {
      response = failure(`The candidate tree changed while the variant was observed: ${after.error}`);
      response.durationMs = Date.now() - started;
    } else if (
      after.tree.commit !== variant.commit ||
      after.tree.tree !== variant.tree ||
      after.tree.treeDigest !== variant.treeDigest ||
      after.tree.workspace !== variant.workspace ||
      after.tree.binaryDigest !== variant.binaryDigest ||
      after.tree.uiDigest !== variant.uiDigest ||
      JSON.stringify(after.tree.buildStamp) !== JSON.stringify(variant.buildStamp)
    ) {
      response = failure("The candidate build changed while the variant was observed.");
      response.durationMs = Date.now() - started;
    } else {
      response = { ...response, observedTree: variant };
    }
  }
} catch (error) {
  response = failure(`The browser runner failed: ${String(error?.message ?? error)}`);
  response.durationMs = Date.now() - started;
} finally {
  killBrowserTree("SIGKILL");
  browserTree?.stop();
  browserTree = null;
  await cleanupTemp();
}
await answer(response);
