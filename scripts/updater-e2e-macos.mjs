// Drives the real desktop updater end to end on macOS arm64 with a throwaway minisign
// key pair and a loopback update server. It never reads or writes the release key,
// endpoint or environment; every secret is generated under a temporary work directory.
// Usage: node scripts/updater-e2e-macos.mjs [--keep] [--reuse <workdir>]
import { execFileSync, spawn } from "node:child_process";
import { createServer } from "node:http";
import {
  cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, statSync, writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { smokeAppEnvironment } from "./smoke-app-environment.mjs";
import { executableName, isSignatureRejection, isVersionBindingRejection, latestManifest, readPlistString, serviceVersion, shortVersion } from "./updater-e2e-lib.mjs";

if (process.platform !== "darwin" || process.arch !== "arm64") {
  console.log(`SKIP: the updater e2e runs on macOS arm64 only; this is ${process.platform}/${process.arch}.`);
  process.exit(0);
}

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const desktop = join(root, "desktop");
const bundleDir = join(desktop, "src-tauri/target/release/bundle/macos");
const appName = "Orbyn Engineering.app";
const archiveName = `${appName}.tar.gz`;
const profile = "updater-e2e";
const startLimitMs = 90_000;
const updateLimitMs = 120_000;
const args = process.argv.slice(2);
let keep = false;
let reuse = null;
for (let index = 0; index < args.length; index += 1) {
  if (args[index] === "--keep") keep = true;
  else if (args[index] === "--reuse") {
    const value = args[index + 1];
    if (!value || value.startsWith("--")) usage("--reuse needs a work directory.");
    reuse = resolve(value);
    index += 1;
  } else usage(`unknown argument: ${args[index]}`);
}
if (reuse) {
  if (!existsSync(reuse) || !statSync(reuse).isDirectory()) usage(`no work directory at ${reuse}`);
  reuse = realpathSync(reuse);
}
function usage(message) {
  console.error(message);
  console.error("usage: node scripts/updater-e2e-macos.mjs [--keep] [--reuse <workdir>]");
  process.exit(2);
}
function stage(title) {
  console.log(`\n== ${title}`);
}
function expect(condition, message) {
  if (!condition) throw new Error(message);
}
function run(command, commandArgs, options = {}) {
  return execFileSync(command, commandArgs, { cwd: desktop, stdio: "inherit", ...options });
}
function until(limit, what, check) {
  const end = Date.now() + limit;
  return (async () => {
    for (;;) {
      const value = await check();
      if (value) return value;
      if (Date.now() > end) throw new Error(`timed out: ${what}`);
      await delay(200);
    }
  })();
}

const work = reuse ?? mkdtempSync(join(realpathSync(tmpdir()), "orbyn-updater-e2e-"));
const keyDir = join(work, "keys");
const mainKey = join(keyDir, "updater.key");
const wrongKey = join(keyDir, "wrong.key");
const aApp = join(work, "app-a", appName);
const bArchive = join(work, "app-b", archiveName);
const bSignature = `${bArchive}.sig`;
const bWrongSignature = join(work, "app-b", "wrong-key.sig");
const sandboxRoot = join(work, "sandboxes");
const pub = (key) => `${key}.pub`;

function cleanEnvironment(extra = {}) {
  const env = { ...process.env, CI: "true" };
  for (const name of [
    "APPLE_CERTIFICATE", "APPLE_CERTIFICATE_PASSWORD", "APPLE_SIGNING_IDENTITY", "APPLE_ID", "APPLE_PASSWORD",
    "APPLE_TEAM_ID", "APPLE_PROVIDER_SHORT_NAME", "APPLE_API_KEY", "APPLE_API_ISSUER", "APPLE_API_KEY_PATH", "CARGO_BUILD_TARGET", "CARGO_TARGET_DIR", "ORBYN_TARGET",
    "TAURI_SIGNING_PRIVATE_KEY", "TAURI_SIGNING_PRIVATE_KEY_PASSWORD", "TAURI_SIGNING_PRIVATE_KEY_PATH",
    "ORBYN_UPDATE_PUBKEY", "ORBYN_UPDATE_ENDPOINT",
  ]) delete env[name];
  return { ...env, ...extra };
}
function ensureKeys() {
  for (const [key, label] of [[mainKey, "main"], [wrongKey, "second"]]) {
    if (existsSync(key) && existsSync(pub(key))) continue;
    for (const path of [key, pub(key)]) if (existsSync(path)) rmSync(path, { force: true });
    mkdirSync(keyDir, { recursive: true });
    console.log(`Generating the ${label} throwaway minisign key pair (contents are never printed).`);
    run("npx", ["tauri", "signer", "generate", "--ci", "-w", key, "-p", ""], { env: cleanEnvironment() });
    expect(existsSync(key) && existsSync(pub(key)), `tauri signer generate wrote no key pair at ${key}.`);
  }
}
function buildConfig(version) {
  return JSON.stringify({
    version,
    // The single-instance plugin keys a fixed /tmp socket on the identifier, not on TMPDIR: an installed Orbyn app (or any
    // other copy with the real identifier) would make every launch here hand off to it and exit 0. A throwaway identifier
    // keeps the test apps apart from a real install.
    identifier: "com.kinqsradio.orbyn.engineering.updater-e2e",
    // LaunchServices drops the sandbox on restart; an impossible minimum makes Tauri use its direct-spawn fallback.
    bundle: { createUpdaterArtifacts: true, macOS: { signingIdentity: "-", hardenedRuntime: false, minimumSystemVersion: "99.0" } },
    // Tauri signs the updater archive for this key; the shell reads ORBYN_UPDATE_PUBKEY at compile time.
    plugins: { updater: { dangerousInsecureTransportProtocol: true, pubkey: readFileSync(pub(mainKey), "utf8").trim() } },
  });
}
function buildEnvironment(port) {
  return cleanEnvironment({
    ORBYN_UPDATE_PUBKEY: readFileSync(pub(mainKey), "utf8").trim(),
    ORBYN_UPDATE_ENDPOINT: `http://127.0.0.1:${port}/latest.json`,
    TAURI_SIGNING_PRIVATE_KEY: readFileSync(mainKey, "utf8").trim(),
    TAURI_SIGNING_PRIVATE_KEY_PASSWORD: "",
    ORBYN_CARGO_PROFILE: profile,
  });
}
function plistOf(app) {
  return join(app, "Contents", "Info.plist");
}
function versionOf(app) {
  const plist = plistOf(app);
  return existsSync(plist) ? shortVersion(readFileSync(plist, "utf8")) : undefined;
}
function build(version) {
  stage(`(c) build app ${version}`);
  try {
    run("npm", ["run", "build", "--", "--config", buildConfig(version), "--bundles", "app"], { env: buildEnvironment(updateServer.port) });
  } catch (error) {
    throw new Error(`npm run build for ${version} failed: ${error.message}`);
  }
  const built = join(bundleDir, appName);
  expect(existsSync(built), `the ${version} build produced no ${built}.`);
  expect(versionOf(built) === version, `the ${version} build reports Info.plist version ${versionOf(built) ?? "missing"}.`);
  expect(readPlistString(readFileSync(plistOf(built), "utf8"), "LSMinimumSystemVersion") === "99.0", "the e2e build must force Tauri's direct-spawn restart fallback.");
}
function generatedArchive() {
  const expected = join(bundleDir, archiveName);
  if (existsSync(expected)) return expected;
  const found = readdirSync(bundleDir).filter((name) => name.endsWith(".app.tar.gz"));
  expect(found.length === 1, `expected one updater archive in ${bundleDir}, found ${found.join(", ") || "none"}.`);
  return join(bundleDir, found[0]);
}
function copyBuild(version, destination) {
  stage(`(c) preserve app ${version} for the cases`);
  const sourceArchive = generatedArchive();
  const sourceSignature = `${sourceArchive}.sig`;
  expect(existsSync(sourceSignature), `the ${version} build has no updater signature at ${sourceSignature}.`);
  mkdirSync(destination, { recursive: true });
  rmSync(join(destination, appName), { recursive: true, force: true });
  cpSync(join(bundleDir, appName), join(destination, appName), { recursive: true, verbatimSymlinks: true });
  cpSync(sourceArchive, join(destination, archiveName));
  cpSync(sourceSignature, join(destination, `${archiveName}.sig`));
  console.log(`Preserved ${version}: ${join(destination, appName)} and ${join(destination, archiveName)}.`);
}
function ensureWrongSignature() {
  if (existsSync(bWrongSignature)) return;
  ensureKeys();
  const scratch = join(work, "wrong-key-sign");
  mkdirSync(scratch, { recursive: true });
  const copy = join(scratch, archiveName);
  cpSync(bArchive, copy);
  console.log("Signing app B with the second throwaway key for the wrong-key case.");
  try {
    run("npx", ["tauri", "signer", "sign", "-f", wrongKey, "-p", "", "--app-version", "0.1.1", copy], {
      env: cleanEnvironment(), stdio: ["ignore", "pipe", "pipe"],
    });
  } catch (error) {
    throw new Error(`tauri signer sign with the second key failed: ${error.message}`);
  }
  const signature = `${copy}.sig`;
  expect(existsSync(signature), `the second-key signature was not written to ${signature}.`);
  writeFileSync(bWrongSignature, readFileSync(signature, "utf8").trim());
}
async function prepareArtifacts() {
  const aReady = existsSync(aApp) && versionOf(aApp) === "0.1.0";
  const bReady = existsSync(bArchive) && existsSync(bSignature);
  if (aReady && bReady && existsSync(bWrongSignature)) {
    console.log(`Reusing app A, app B and both signatures from ${work}.`);
    return;
  }
  ensureKeys();
  if (!aReady) {
    build("0.1.0");
    copyBuild("0.1.0", join(work, "app-a"));
  }
  if (!bReady) {
    build("0.1.1");
    copyBuild("0.1.1", join(work, "app-b"));
    rmSync(bWrongSignature, { force: true });
  }
  ensureWrongSignature();
}
function startUpdateServer() {
  // A fixed port: app A has the endpoint compiled in, so a reused build must find the server on the same one.
  stage("(b) start the update server on a fixed loopback port");
  const state = { manifest: null, archive: null };
  const counts = { latest: 0 };
  const server = createServer((request, response) => {
    if (request.method !== "GET") return response.writeHead(405).end();
    let pathname;
    try {
      pathname = decodeURIComponent(new URL(request.url, "http://127.0.0.1").pathname);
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
    if (state.archive && pathname === `/${archiveName}`) {
      response.writeHead(200, { "Content-Type": "application/gzip", "Content-Length": state.archive.length });
      return response.end(state.archive);
    }
    response.writeHead(404).end("not found");
  });
  return new Promise((resolveServer, reject) => {
    server.once("error", reject);
    server.listen(Number(process.env.ORBYN_UPDATER_E2E_PORT) || 47155, "127.0.0.1", () => {
      server.off("error", reject);
      const port = server.address().port;
      console.log(`Update server listening on http://127.0.0.1:${port}/latest.json (loopback only).`);
      resolveServer({
        server, port, counts,
        setManifest(manifest) {
          state.manifest = manifest;
        },
        setArchive(bytes) {
          state.archive = bytes;
        },
        async close() {
          server.closeAllConnections?.();
          await new Promise((done) => server.close(done));
        },
      });
    });
  });
}
function manifestFor(version, signature) {
  return latestManifest({
    version,
    notes: `Throwaway updater e2e release ${version}.`,
    pubDate: new Date().toISOString(),
    signature,
    url: `http://127.0.0.1:${updateServer.port}/${encodeURIComponent(archiveName)}`,
  });
}
function readService(sandbox, environment) {
  const handle = join(environment.ORBYN_DATA_DIR, "service.json");
  if (!existsSync(handle)) return null;
  try {
    const service = JSON.parse(readFileSync(handle, "utf8"));
    return service?.url && service?.token ? service : null;
  } catch {
    return null;
  }
}
async function api(service, method, path, body) {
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
async function request(run, method, path, body) {
  const service = readService(run.sandbox, run.environment);
  if (!service) throw new Error("the app has no service.json yet.");
  return api(service, method, path, body);
}
async function getStatus(run) {
  const response = await request(run, "GET", "/api/updates?refresh=1");
  if (response.status !== 200) throw new Error(`GET /api/updates: ${response.status} ${JSON.stringify(response.body)}`);
  return response.body;
}
async function tryStatus(run) {
  try {
    return await getStatus(run);
  } catch {
    return null;
  }
}
async function tryInfo(run) {
  try {
    const response = await request(run, "GET", "/api/info");
    return response.status === 200 ? response.body : null;
  } catch {
    return null;
  }
}
function launch(run) {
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
function sandboxEnvironment(sandbox) {
  const { environment, directories } = smokeAppEnvironment(process.env, sandbox, process.platform, {});
  delete environment.ORBYN_OFFLINE;
  environment.ORBYN_DEV_DISABLE_PERSON_KEY = "1";
  for (const directory of directories) mkdirSync(directory, { recursive: true });
  return environment;
}
function makeRun(sandbox, environment, installed) {
  const executable = executableName(readFileSync(plistOf(installed), "utf8"));
  expect(executable, `the installed app has no CFBundleExecutable: ${plistOf(installed)}.`);
  return { sandbox, environment, appPath: installed, exe: join(installed, "Contents", "MacOS", executable), child: null, tracker: null };
}
function processTable() {
  try {
    return execFileSync("ps", ["-axww", "-o", "pid=,command="], { encoding: "utf8" })
      .split("\n").map((line) => /^\s*(\d+)\s+(.*)$/.exec(line)).filter(Boolean)
      .map((match) => ({ pid: Number(match[1]), command: match[2] }))
      .filter(({ pid }) => pid !== process.pid);
  } catch {
    return [];
  }
}
function pidsUnder(sandbox) {
  return processTable().filter(({ command }) => command.includes(sandbox)).map(({ pid }) => pid);
}
function appPids(run) {
  return processTable().filter(({ command }) => command.includes(run.exe)).map(({ pid }) => pid);
}
async function killUnder(sandbox) {
  for (const signal of ["SIGTERM", "SIGKILL"]) {
    const pids = pidsUnder(sandbox);
    if (pids.length === 0) return;
    for (const pid of pids) {
      try {
        process.kill(pid, signal);
      } catch {
        // It went first.
      }
    }
    await delay(signal === "SIGTERM" ? 1000 : 500);
  }
}
async function stopApp(run) {
  if (run.child?.running) {
    try {
      run.child.kill("SIGTERM");
    } catch {
      // It went first.
    }
    await Promise.race([run.child.exited, delay(10_000)]);
  }
  await killUnder(run.sandbox);
}
function tracker() {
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
async function waitForService(run) {
  return until(startLimitMs, "the app never started its service", () => {
    if (!run.child.running) throw new Error(`the app exited during startup.\n${run.child.tail()}`);
    return readService(run.sandbox, run.environment);
  });
}
async function waitForStatus(run, what, accepts) {
  let lastError = null;
  try {
    return await until(updateLimitMs, what, async () => {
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
async function checkUntilAvailable(run, version) {
  const response = await request(run, "POST", "/api/updates/check");
  if (response.status !== 200) throw new Error(`POST /api/updates/check: ${response.status} ${JSON.stringify(response.body)}`);
  return waitForStatus(run, `the check to offer ${version}`, (status) => {
    if (status.app.unconfigured) throw new Error("the build has no update channel.");
    if (status.app.phase === "available" && status.app.latest === version && status.app.release_id) return status;
    return null;
  });
}
async function download(run, app) {
  const response = await request(run, "POST", "/api/updates/app/download", { release_id: app.release_id, operation: app.operation });
  if (response.status !== 202) throw new Error(`POST /api/updates/app/download: ${response.status} ${JSON.stringify(response.body)}`);
}
async function downloadUntilSettled(run, app) {
  await download(run, app);
  return waitForStatus(run, "the download to finish", (status) => {
    if (status.app.phase === "ready" || status.app.failed_phase || status.app.update_error) return status;
    return null;
  });
}
async function checkNoUpdate(run) {
  // The endpoint announces the version that is already installed; an earlier case may have left a newer one served.
  updateServer.setManifest(manifestFor("0.1.0", readFileSync(bSignature, "utf8")));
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
async function caseHappy(run) {
  updateServer.setManifest(manifestFor("0.1.1", readFileSync(bSignature, "utf8")));
  const found = await checkUntilAvailable(run, "0.1.1");
  const settled = await downloadUntilSettled(run, found.app);
  if (settled.app.phase !== "ready") throw new Error(`the download was refused: ${settled.app.update_error ?? "no ready update"}.`);
  const oldPid = run.child.pid;
  const response = await request(run, "POST", "/api/updates/app/apply", {
    release_id: settled.app.release_id,
    operation: settled.app.operation,
  });
  if (response.status !== 202) throw new Error(`POST /api/updates/app/apply: ${response.status} ${JSON.stringify(response.body)}`);
  const exited = await Promise.race([run.child.exited, delay(90_000).then(() => null)]);
  if (!exited) {
    const status = await tryStatus(run);
    throw new Error(`the old process did not exit after applying${status?.app?.update_error ? `: ${status.app.update_error}` : "."}`);
  }
  await until(60_000, "the installed Info.plist to report 0.1.1", () => versionOf(run.appPath) === "0.1.1");
  // /api/info reports the sidecar service's own crate version, not the shell's, so it cannot show 0.1.1 here: the proof
  // is the installed Info.plist plus a new app process whose service answers from the sandbox.
  const info = await until(updateLimitMs, "a relaunched app whose service answers", async () => {
    if (!appPids(run).some((pid) => pid !== oldPid)) return null;
    return tryInfo(run);
  });
  return `installed 0.1.1 and relaunched; service answered (reports its own crate version ${serviceVersion(info)})`;
}
async function refusedCase(run, version, signature, name, isExpectedReason, reasonName) {
  updateServer.setManifest(manifestFor(version, signature));
  const found = await checkUntilAvailable(run, version);
  const settled = await downloadUntilSettled(run, found.app);
  expect(settled.app.phase !== "ready", `the ${name} update reached ready.`);
  expect(settled.app.failed_phase === "downloading", `the ${name} update failed in phase ${settled.app.failed_phase ?? "none"}.`);
  expect(settled.app.update_error, `the ${name} update reported no error.`);
  // Any failure would also stop before ready; only the expected rejection proves the check that case exists for.
  expect(isExpectedReason(settled.app.update_error), `the ${name} update failed for another reason than ${reasonName}: ${settled.app.update_error}`);
  await delay(500);
  expect(versionOf(run.appPath) === "0.1.0", `the ${name} update changed the installed version to ${versionOf(run.appPath)}.`);
  const info = await until(30_000, "/api/info after the refused update", () => tryInfo(run));
  expect(serviceVersion(info) === "0.1.0", `the service reports ${serviceVersion(info)}, not 0.1.0.`);
  return `refused before ready with "${settled.app.update_error}"; installed 0.1.0`;
}
function caseWrongKey(run) {
  return refusedCase(run, "0.1.1", readFileSync(bWrongSignature, "utf8"), "wrong-key", isSignatureRejection, "a signature or key mismatch");
}
function caseVersionBinding(run) {
  return refusedCase(run, "0.1.2", readFileSync(bSignature, "utf8"), "mismatched version binding", (message) => isVersionBindingRejection(message, "0.1.1", "0.1.2"), "the signed 0.1.1 against the announced 0.1.2");
}
async function runCase(index, name, scenario) {
  stage(`(e)/(f) case ${index}: ${name}`);
  const sandbox = join(sandboxRoot, `case-${index}`);
  await killUnder(sandbox);
  rmSync(sandbox, { recursive: true, force: true });
  mkdirSync(sandbox, { recursive: true });
  const environment = sandboxEnvironment(sandbox);
  const installed = join(sandbox, "installed", appName);
  cpSync(aApp, installed, { recursive: true, verbatimSymlinks: true });
  const run = makeRun(sandbox, environment, installed);
  const track = tracker();
  run.tracker = track;
  console.log(`Installed app A into ${installed}.`);
  try {
    run.child = launch(run);
    await waitForService(run);
    track.start(run);
    const detail = await scenario(run);
    console.log(`CASE ${index} ${name}: PASS (phases: ${track.format()})${detail ? ` — ${detail}` : ""}`);
  } catch (error) {
    failures += 1;
    const tail = run.child?.tail?.() ?? "";
    console.log(`CASE ${index} ${name}: FAIL (phases: ${track.format()}) — ${error.message}`);
    if (tail) console.log(`App output tail:\n${tail}`);
  } finally {
    await track.stop();
    await stopApp(run);
  }
}
let failures = 0;
let updateServer = null;
try {
  stage("(a) work directory");
  console.log(reuse ? `Reusing work directory ${work}.` : `Work directory ${work}.`);
  if (!reuse) {
    stage("(a) throwaway minisign keys");
    ensureKeys();
  } else if (existsSync(mainKey) || existsSync(wrongKey)) {
    console.log("Reusing the throwaway key files already in the work directory.");
  }
  updateServer = await startUpdateServer();
  await prepareArtifacts();
  stage("(d) serve latest.json and app B from the loopback server");
  updateServer.setArchive(readFileSync(bArchive));
  updateServer.setManifest(manifestFor("0.1.0", readFileSync(bSignature, "utf8")));
  console.log(`Serving latest.json for darwin-aarch64; archive ${archiveName}.`);
  await runCase(1, "happy path", caseHappy);
  await runCase(2, "wrong key", caseWrongKey);
  await runCase(3, "version binding", caseVersionBinding);
  await runCase(4, "no update", checkNoUpdate);
} catch (error) {
  failures += 1;
  console.error(`\nFAIL: ${error.message}`);
} finally {
  stage("(g) cleanup");
  if (updateServer) {
    try {
      await updateServer.close();
    } catch (error) {
      console.warn(`Closing the update server: ${error.message}`);
    }
  }
  try {
    await killUnder(sandboxRoot);
  } catch (error) {
    console.warn(`Stopping the test apps: ${error.message}`);
  }
  if (keep || reuse) console.log(`Kept work directory ${work}.`);
  else {
    try {
      rmSync(work, { recursive: true, force: true, maxRetries: 5, retryDelay: 500 });
      console.log(`Removed work directory ${work}.`);
    } catch (error) {
      console.warn(`Left ${work} behind: ${error.message}`);
    }
  }
}
if (failures > 0) {
  console.error(`\nUpdater e2e finished with ${failures} failure(s).`);
  process.exitCode = 1;
} else {
  console.log("\nUpdater e2e cases all passed.");
}
