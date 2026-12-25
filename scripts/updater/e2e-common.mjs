// Shared runtime helpers for scripts/updater-e2e-macos.mjs and scripts/updater-e2e-windows.mjs:
// CLI argument parsing, loopback update server, service HTTP client, child process launcher,
// phase tracker, updater polling/download/no-update check, and refused-update scenarios.
import { execFileSync, spawn } from "node:child_process";
import { createServer } from "node:http";
import { existsSync, readFileSync, realpathSync, statSync } from "node:fs";
import { join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { isSignatureRejection, isVersionBindingRejection, serviceVersion } from "../updater-e2e-lib.mjs";

export const START_LIMIT_MS = 90_000;
export const UPDATE_LIMIT_MS = 120_000;

export function parseUpdaterE2eArgs(argv, scriptLabel, { exit = (code) => process.exit(code) } = {}) {
  const usage = (message) => {
    console.error(message);
    console.error(`usage: node ${scriptLabel} [--keep] [--reuse <workdir>]`);
    exit(2);
    throw new Error(message);
  };
  let keep = false;
  let reuse = null;
  for (let index = 0; index < argv.length; index += 1) {
    if (argv[index] === "--keep") keep = true;
    else if (argv[index] === "--reuse") {
      const value = argv[index + 1];
      if (!value || value.startsWith("--")) usage("--reuse needs a work directory.");
      reuse = resolve(value);
      index += 1;
    } else usage(`unknown argument: ${argv[index]}`);
  }
  if (reuse) {
    if (!existsSync(reuse) || !statSync(reuse).isDirectory()) usage(`no work directory at ${reuse}`);
    reuse = realpathSync(reuse);
  }
  return { keep, reuse };
}

export function stage(title) {
  console.log(`\n== ${title}`);
}

export function expect(condition, message) {
  if (!condition) throw new Error(message);
}

export function createRunner(cwd) {
  return (command, commandArgs, options = {}) => execFileSync(command, commandArgs, { cwd, stdio: "inherit", ...options });
}

export function until(limit, what, check, { intervalMs = 200 } = {}) {
  const end = Date.now() + limit;
  return (async () => {
    for (;;) {
      const value = await check();
      if (value) return value;
      if (Date.now() > end) throw new Error(`timed out: ${what}`);
      await delay(intervalMs);
    }
  })();
}

export function startUpdateServer({
  port = Number(process.env.ORBYN_UPDATER_E2E_PORT) || 47155,
  contentType = "application/octet-stream",
  log = true,
} = {}) {
  // A fixed port: app A has the endpoint compiled in, so a reused build must find the server on the same one.
  if (log) stage("(b) start the update server on a fixed loopback port");
  const state = { manifest: null, archive: null, archiveName: null };
  const counts = { latest: 0 };
  const server = createServer((req, response) => {
    if (req.method !== "GET") return response.writeHead(405).end();
    let pathname;
    try {
      pathname = decodeURIComponent(new URL(req.url, "http://127.0.0.1").pathname);
    } catch {
      return response.writeHead(400).end();
    }
    if (pathname === "/latest.json") {
      if (!state.manifest) return response.writeHead(503).end("the manifest is not set yet");
      counts.latest += 1;
      const body = JSON.stringify(state.manifest);
      response.writeHead(200, { "Content-Type": "application/json", "Content-Length": Buffer.byteLength(body) });
      return response.end(body);
    }
    if (state.archive && state.archiveName && pathname === `/${state.archiveName}`) {
      response.writeHead(200, { "Content-Type": contentType, "Content-Length": state.archive.length });
      return response.end(state.archive);
    }
    response.writeHead(404).end("not found");
  });
  return new Promise((resolveServer, reject) => {
    server.once("error", reject);
    server.listen(port, "127.0.0.1", () => {
      server.off("error", reject);
      const boundPort = server.address().port;
      if (log) console.log(`Update server listening on http://127.0.0.1:${boundPort}/latest.json (loopback only).`);
      resolveServer({
        server,
        port: boundPort,
        counts,
        setManifest(manifest) {
          state.manifest = manifest;
        },
        setArchive(bytes, name) {
          state.archive = bytes;
          state.archiveName = name;
        },
        async close() {
          server.closeAllConnections?.();
          await new Promise((done) => server.close(done));
        },
      });
    });
  });
}

/** The file the app's service publishes its URL, token and pid in, inside this case's data folder. */
export function serviceHandle(environment) {
  return join(environment.ORBYN_DATA_DIR, "service.json");
}

export function readService(environment) {
  const handle = serviceHandle(environment);
  if (!existsSync(handle)) return null;
  try {
    const service = JSON.parse(readFileSync(handle, "utf8"));
    return service?.url && service?.token ? service : null;
  } catch {
    return null;
  }
}

export async function api(service, method, path, body) {
  const response = await fetch(new URL(path, service.url), {
    method,
    headers: { Authorization: `Bearer ${service.token}`, ...(body === undefined ? {} : { "Content-Type": "application/json" }) },
    body: body === undefined ? undefined : JSON.stringify(body),
    signal: AbortSignal.timeout(60_000),
  });
  const text = await response.text();
  let parsed = text;
  try {
    parsed = JSON.parse(text);
  } catch {
    // Kept as text for the failure message.
  }
  return { status: response.status, body: parsed };
}

export async function request(run, method, path, body) {
  const service = readService(run.environment);
  if (!service) throw new Error("the app has no service.json yet.");
  return api(service, method, path, body);
}

export async function getStatus(run) {
  const response = await request(run, "GET", "/api/updates?refresh=1");
  if (response.status !== 200) throw new Error(`GET /api/updates: ${response.status} ${JSON.stringify(response.body)}`);
  return response.body;
}

export async function tryStatus(run) {
  try {
    return await getStatus(run);
  } catch {
    return null;
  }
}

export async function tryInfo(run) {
  try {
    const response = await request(run, "GET", "/api/info");
    return response.status === 200 ? response.body : null;
  } catch {
    return null;
  }
}

export function launch(run) {
  const child = spawn(run.exe, [], { env: run.environment, stdio: ["ignore", "ignore", "pipe"] });
  child.running = true;
  child.exited = new Promise((done) => {
    child.once("exit", (code, signal) => done({ code, signal }));
    child.once("error", (error) => done({ error }));
  });
  child.exited.then(() => {
    child.running = false;
  });
  let tail = "";
  child.stderr.on("data", (chunk) => {
    tail = (tail + chunk).slice(-4000);
  });
  child.tail = () => tail;
  return child;
}

export function tracker() {
  const phases = [];
  const failed = [];
  let last = null;
  let stopped = false;
  let loop = Promise.resolve();
  function observe(app) {
    if (!app || typeof app.phase !== "string") return;
    if (app.phase !== last) {
      phases.push(app.phase);
      last = app.phase;
    }
    if (typeof app.failed_phase === "string" && !failed.includes(app.failed_phase)) failed.push(app.failed_phase);
  }
  function start(run) {
    loop = (async () => {
      while (!stopped) {
        const status = await tryStatus(run);
        if (status) observe(status.app);
        await delay(150);
      }
    })();
  }
  async function stop() {
    stopped = true;
    await Promise.race([loop, delay(2000)]);
  }
  function format() {
    const phaseText = phases.join(" -> ") || "none observed";
    return failed.length ? `${phaseText} (failed: ${failed.join(", ")})` : phaseText;
  }
  return { observe, start, stop, format };
}

export async function waitForStatus(run, what, accepts, limitMs = UPDATE_LIMIT_MS) {
  let lastError = null;
  try {
    return await until(limitMs, what, async () => {
      let status;
      try {
        status = await getStatus(run);
        lastError = null;
      } catch (error) {
        lastError = error;
        return null;
      }
      run.tracker?.observe(status.app);
      return accepts(status) ? status : null;
    });
  } catch (error) {
    if (lastError && error.message.startsWith("timed out:")) throw lastError;
    throw error;
  }
}

export async function checkUntilAvailable(run, version, limitMs = UPDATE_LIMIT_MS) {
  const response = await request(run, "POST", "/api/updates/check");
  if (response.status !== 200) throw new Error(`POST /api/updates/check: ${response.status} ${JSON.stringify(response.body)}`);
  return waitForStatus(run, `the check to offer ${version}`, (status) => {
    if (status.app.unconfigured) throw new Error("the build has no update channel.");
    if (status.app.phase === "available" && status.app.latest === version && status.app.release_id) return status;
    return null;
  }, limitMs);
}

export async function download(run, app) {
  const response = await request(run, "POST", "/api/updates/app/download", { release_id: app.release_id, operation: app.operation });
  if (response.status !== 202) throw new Error(`POST /api/updates/app/download: ${response.status} ${JSON.stringify(response.body)}`);
}

export async function downloadUntilSettled(run, app, limitMs = UPDATE_LIMIT_MS) {
  await download(run, app);
  return waitForStatus(run, "the download to finish", (status) => {
    if (status.app.phase === "ready" || status.app.failed_phase || status.app.update_error) return status;
    return null;
  }, limitMs);
}

export async function checkNoUpdate(run, { updateServer, manifest }) {
  // The endpoint announces the version that is already installed; an earlier case may have left a newer one served.
  updateServer.setManifest(manifest);
  const before = updateServer.counts.latest;
  const response = await request(run, "POST", "/api/updates/check");
  if (response.status !== 200) throw new Error(`POST /api/updates/check: ${response.status} ${JSON.stringify(response.body)}`);
  await until(30_000, "the check to reach the loopback server", () => updateServer.counts.latest > before);
  await delay(750);
  const status = await getStatus(run);
  run.tracker?.observe(status.app);
  // A failed check also leaves nothing to offer, so a clean outcome must be proved, not assumed.
  expect(!status.error, `the no-update check failed: ${status.error}.`);
  expect(status.checked_at, "the no-update check never recorded a successful check.");
  expect(!status.app.update_error && !status.app.failed_phase, `the no-update check reports an app error: ${status.app.update_error ?? status.app.failed_phase}.`);
  expect(status.app.phase === "idle", `the no-update check left phase ${status.app.phase}.`);
  expect(status.app.latest === null, `the no-update check still reports latest ${status.app.latest}.`);
  expect(status.app.release_id == null, `the no-update check still reports release_id ${status.app.release_id}.`);
  return "phase idle, no latest release";
}

export async function refusedCase(run, {
  updateServer,
  manifest,
  version,
  name,
  isExpectedReason,
  reasonName,
  assertStillInstalled,
  limitMs = UPDATE_LIMIT_MS,
}) {
  updateServer.setManifest(manifest);
  const found = await checkUntilAvailable(run, version, limitMs);
  const settled = await downloadUntilSettled(run, found.app, limitMs);
  expect(settled.app.phase !== "ready", `the ${name} update reached ready.`);
  expect(settled.app.failed_phase === "downloading", `the ${name} update failed in phase ${settled.app.failed_phase ?? "none"}.`);
  expect(settled.app.update_error, `the ${name} update reported no error.`);
  // Any failure would also stop before ready; only the expected rejection proves the check that case exists for.
  expect(isExpectedReason(settled.app.update_error), `the ${name} update failed for another reason than ${reasonName}: ${settled.app.update_error}`);
  await delay(500);
  assertStillInstalled(run, name);
  const info = await until(30_000, "/api/info after the refused update", () => tryInfo(run));
  expect(serviceVersion(info) === "0.1.0", `the service reports ${serviceVersion(info)}, not 0.1.0.`);
  return `refused before ready with "${settled.app.update_error}"; installed 0.1.0`;
}

export function createRefusedCases({
  updateServer,
  manifestFor,
  getSignature,
  getWrongSignature,
  assertStillInstalled,
  limitMs = UPDATE_LIMIT_MS,
}) {
  return {
    caseWrongKey: (run) => refusedCase(run, {
      updateServer,
      manifest: manifestFor("0.1.1", getWrongSignature()),
      version: "0.1.1",
      name: "wrong-key",
      isExpectedReason: isSignatureRejection,
      reasonName: "a signature or key mismatch",
      assertStillInstalled,
      limitMs,
    }),
    caseVersionBinding: (run) => refusedCase(run, {
      updateServer,
      manifest: manifestFor("0.1.2", getSignature()),
      version: "0.1.2",
      name: "mismatched version binding",
      isExpectedReason: (message) => isVersionBindingRejection(message, "0.1.1", "0.1.2"),
      reasonName: "the signed 0.1.1 against the announced 0.1.2",
      assertStillInstalled,
      limitMs,
    }),
  };
}
