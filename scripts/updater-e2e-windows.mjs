// Drives the real desktop updater end to end on Windows x64 with a throwaway minisign key pair
// and a loopback update server. It never reads or writes the release key, endpoint, environment
// or code-signing identity; every secret is generated under a temporary work directory.
// Usage: node scripts/updater-e2e-windows.mjs [--keep] [--reuse <workdir>]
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
import {
  isSignatureRejection, isVersionBindingRejection, latestManifest, namesVersion, relaunchUserEnv, withRelaunchEnvironment, serviceVersion, windowsBundle,
} from "./updater-e2e-lib.mjs";

if (process.platform !== "win32" || process.arch !== "x64") {
  console.log(`SKIP: the updater e2e runs on Windows x64 only; this is ${process.platform}/${process.arch}.`);
  process.exit(0);
}

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const desktop = join(root, "desktop");
const bundleDir = join(desktop, "src-tauri/target/release/bundle/nsis");
// The throwaway name, not only the throwaway identifier: the installer names its per-user directory,
// its uninstall entry and the single-instance mutex after the product, so this keeps the test apps,
// and everything they leave behind, apart from a real install. The directory itself follows the
// `LOCALAPPDATA` the installer inherits, which is the case sandbox here (docs/releasing.md).
const productName = "Orbyn Engineering Updater E2E";
// The updater manifest key an NSIS release publishes: the plugin tries `{os}-{arch}-{bundle}` first.
const target = "windows-x86_64-nsis";
const profile = "updater-e2e";
const uninstallKey = "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall";
const startLimitMs = 90_000;
const updateLimitMs = 120_000;
const installLimitMs = 180_000;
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
  console.error("usage: node scripts/updater-e2e-windows.mjs [--keep] [--reuse <workdir>]");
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
/** One PowerShell answer, trimmed. Used for the process table and the version resources it reads. */
function powershell(script) {
  return execFileSync("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", script], {
    encoding: "utf8", stdio: ["ignore", "pipe", "ignore"],
  }).trim();
}

/** Whether this process already holds the administrator token: GitHub windows-2022 runs so with UAC off. */
function isElevated() {
  try {
    return powershell("([Security.Principal.WindowsPrincipal] [Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)").toLowerCase() === "true";
  } catch {
    return false;
  }
}

/** The user profile's ORBYN_* variables, as a plain object. */
function readUserOrbyEnv() {
  const encoded = powershell("$ErrorActionPreference='Stop';$e=[Environment]::GetEnvironmentVariables('User');$o=@{};$e.Keys|Where-Object{$_ -like 'ORBYN_*'}|ForEach-Object{$o[$_]=[string]$e[$_]};[Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes((ConvertTo-Json -InputObject $o)))");
  const text = Buffer.from(encoded, "base64").toString("utf8").trim();
  return JSON.parse(text);
}

/**
 * Replaces the user profile's ORBYN_* variables with the supplied map.
 * An elevated NSIS relaunch uses the user profile environment (CreateProcessWithTokenW with a
 * NULL environment), so this is how the case hands its sandbox data folder to the restarted app.
 */
function replaceUserOrbyEnv(next) {
  const payload = Buffer.from(JSON.stringify(next), "utf8").toString("base64");
  const script = "$ErrorActionPreference='Stop';$x=[Text.Encoding]::UTF8.GetString([Convert]::FromBase64String([Console]::In.ReadToEnd()))|ConvertFrom-Json;$e=[Environment]::GetEnvironmentVariables('User');$e.Keys|Where-Object{$_ -like 'ORBYN_*'}|ForEach-Object{[Environment]::SetEnvironmentVariable($_,$null,'User')};$x.PSObject.Properties|ForEach-Object{[Environment]::SetEnvironmentVariable($_.Name,[string]$_.Value,'User')}";
  execFileSync("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", script], {
    input: payload, stdio: ["pipe", "ignore", "ignore"],
  });
}

const elevated = isElevated();

function taskkill(pid, force) {
  try {
    execFileSync("taskkill.exe", [...(force ? ["/F"] : []), "/PID", String(pid), ...(force ? ["/T"] : [])], { stdio: "ignore" });
  } catch {
    // It went first.
  }
}

/**
 * A work directory whose path has no space.
 *
 * Each case installs into a directory of its own under this path, and NSIS takes `/D=` unquoted and as
 * the last argument: a path with a space makes the installer exit 0 without installing anything
 * (probed), so a temporary directory that has one is replaced by its 8.3 short form, or the caller sets
 * `ORBYN_UPDATER_E2E_WORK` to a path without spaces.
 */
function workRoot() {
  const chosen = process.env.ORBYN_UPDATER_E2E_WORK?.trim();
  if (chosen) return resolve(chosen);
  const temporary = realpathSync(tmpdir());
  if (!temporary.includes(" ")) return temporary;
  try {
    const short = execFileSync("cmd.exe", ["/c", `for %I in ("${temporary}") do @echo %~sI`], {
      encoding: "utf8", stdio: ["ignore", "pipe", "ignore"],
    }).trim();
    if (short && !short.includes(" ")) return short;
  } catch {
    // Fall through to the error below: a path with a space cannot drive /D.
  }
  throw new Error(`the work directory ${temporary} has a space in its path; set ORBYN_UPDATER_E2E_WORK to a path without one.`);
}

const work = reuse ?? mkdtempSync(join(workRoot(), "orbyn-updater-e2e-"));
const keyDir = join(work, "keys");
const mainKey = join(keyDir, "updater.key");
const wrongKey = join(keyDir, "wrong.key");
const aSetup = join(work, "setup-a", "setup-a.exe");
const bDir = join(work, "app-b");
const bWrongSignature = join(bDir, "wrong-key.sig");
const sandboxRoot = join(work, "sandboxes");
const environments = [];
// App B, the release the server offers: its file name carries the version and is what a release
// publishes, so it is kept and served under its own name rather than renamed.
let appB = null;
// The publisher the installer records, once any uninstall entry has been read (see forgetInstallation).
let publisher = null;
const pub = (key) => `${key}.pub`;

/** App B's updater artifact and signature, read back from the work directory. */
function readAppB() {
  const names = existsSync(bDir) ? readdirSync(bDir) : [];
  const artifacts = names.filter((name) => !name.endsWith(".sig"));
  expect(artifacts.length === 1, `expected one updater artifact in ${bDir}, found ${artifacts.join(", ") || "none"}.`);
  return { name: artifacts[0], path: join(bDir, artifacts[0]), signature: join(bDir, `${artifacts[0]}.sig`) };
}

function cleanEnvironment(extra = {}) {
  const env = { ...process.env, CI: "true" };
  for (const name of [
    "APPLE_CERTIFICATE", "APPLE_CERTIFICATE_PASSWORD", "APPLE_SIGNING_IDENTITY", "APPLE_ID", "APPLE_PASSWORD",
    "APPLE_TEAM_ID", "APPLE_PROVIDER_SHORT_NAME", "APPLE_API_KEY", "APPLE_API_ISSUER", "APPLE_API_KEY_PATH",
    // No Authenticode identity: the e2e must build the unsigned installer the product actually ships
    // today, and an identity here would sign it and hide that behaviour.
    "WINDOWS_CERTIFICATE", "WINDOWS_CERTIFICATE_PASSWORD", "WINDOWS_CERTIFICATE_THUMBPRINT",
    "TAURI_SIGNING_PRIVATE_KEY", "TAURI_SIGNING_PRIVATE_KEY_PASSWORD", "TAURI_SIGNING_PRIVATE_KEY_PATH",
    "CARGO_BUILD_TARGET", "CARGO_TARGET_DIR", "ORBYN_TARGET", "ORBYN_UPDATE_PUBKEY", "ORBYN_UPDATE_ENDPOINT",
  ]) delete env[name];
  return { ...env, ...extra };
}
/**
 * The Tauri CLI's own JS entry, run under this Node.
 *
 * Windows cannot `execFileSync` the `npx`/`npm` `.cmd` shims, and letting `cmd.exe` parse an inline
 * `--config` JSON mangles its quotes, so the CLI is entered the way the shim enters it.
 */
function tauriCli() {
  const manifest = join(desktop, "node_modules/@tauri-apps/cli/package.json");
  expect(existsSync(manifest), `no Tauri CLI at ${manifest}; run npm ci in desktop/.`);
  const declared = JSON.parse(readFileSync(manifest, "utf8"));
  const bin = typeof declared.bin === "string" ? declared.bin : declared.bin?.tauri;
  expect(bin, "@tauri-apps/cli declares no tauri bin.");
  return join(dirname(manifest), bin);
}
function tauri(commandArgs, environment) {
  return run(process.execPath, [tauriCli(), ...commandArgs], { env: environment });
}
function ensureKeys() {
  for (const [key, label] of [[mainKey, "main"], [wrongKey, "second"]]) {
    if (existsSync(key) && existsSync(pub(key))) continue;
    for (const path of [key, pub(key)]) if (existsSync(path)) rmSync(path, { force: true });
    mkdirSync(keyDir, { recursive: true });
    console.log(`Generating the ${label} throwaway minisign key pair (contents are never printed).`);
    try {
      tauri(["signer", "generate", "--ci", "-w", key, "-p", ""], cleanEnvironment());
    } catch (error) {
      throw new Error(`tauri signer generate failed: ${error.message}`);
    }
    expect(existsSync(key) && existsSync(pub(key)), `tauri signer generate wrote no key pair at ${key}.`);
  }
}
function buildConfig(version) {
  return JSON.stringify({
    version,
    productName,
    // The shell's single-instance plugin keys on the identifier, so a real Orbyn install would
    // swallow every launch here. A throwaway identifier keeps the test apps apart from it.
    identifier: "com.kinqsradio.orbyn.engineering.updater-e2e",
    // The NSIS bundle and its updater archive; the installer stays per-user (tauri.conf.json).
    bundle: { createUpdaterArtifacts: true },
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
function build(version) {
  stage(`(c) build app ${version}`);
  const environment = buildEnvironment(updateServer.port);
  const config = join(work, "config", `${version}.json`);
  mkdirSync(dirname(config), { recursive: true });
  writeFileSync(config, buildConfig(version));
  // The two steps `npm run build` in desktop/ runs, invoked directly: prepare-bundle stages the web
  // UI, the service sidecars and the skills library, then the CLI bundles NSIS.
  try {
    run(process.execPath, [join(root, "scripts/prepare-bundle.mjs")], { cwd: root, env: environment });
    tauri(["build", "--bundles", "nsis", "--config", config], environment);
  } catch (error) {
    throw new Error(`the ${version} build failed: ${error.message}`);
  }
  expect(existsSync(bundleDir), `the ${version} build produced no ${bundleDir}.`);
  const produced = windowsBundle(readdirSync(bundleDir), version);
  expect(existsSync(join(bundleDir, produced.setup)), `the ${version} build has no ${produced.setup}.`);
  const signature = join(bundleDir, produced.signature);
  expect(existsSync(signature), `the ${version} build has no updater signature at ${signature}.`);
  console.log(`Built ${version}: ${produced.setup} and updater artifact ${produced.artifact} (+ signature).`);
  return produced;
}
function copyBuild(version, produced, { setup = false, artifact = false } = {}) {
  stage(`(c) preserve ${version} for the cases`);
  const kept = [];
  // A Windows "app" is an installed program, not a portable directory, so what is kept of v1 is the
  // setup that installs it. Only B is served as the update, so A's artifact and signature are not kept.
  if (setup) {
    mkdirSync(dirname(aSetup), { recursive: true });
    cpSync(join(bundleDir, produced.setup), aSetup, { force: true });
    kept.push(aSetup);
  }
  if (artifact) {
    mkdirSync(bDir, { recursive: true });
    cpSync(join(bundleDir, produced.artifact), join(bDir, produced.artifact), { force: true });
    cpSync(join(bundleDir, produced.signature), join(bDir, produced.signature), { force: true });
    kept.push(join(bDir, produced.artifact), join(bDir, produced.signature));
  }
  console.log(`Preserved ${version}: ${kept.join(", ")}.`);
}
function ensureWrongSignature() {
  if (existsSync(bWrongSignature)) return;
  ensureKeys();
  const scratch = join(work, "wrong-key-sign");
  mkdirSync(scratch, { recursive: true });
  const source = appB ?? readAppB();
  const copy = join(scratch, source.name);
  cpSync(source.path, copy, { force: true });
  console.log("Signing app B with the second throwaway key for the wrong-key case.");
  try {
    tauri(["signer", "sign", "-f", wrongKey, "-p", "", "--app-version", "0.1.1", copy], cleanEnvironment());
  } catch (error) {
    throw new Error(`tauri signer sign with the second key failed: ${error.message}`);
  }
  const signature = `${copy}.sig`;
  expect(existsSync(signature), `the second-key signature was not written to ${signature}.`);
  writeFileSync(bWrongSignature, readFileSync(signature, "utf8").trim());
}
async function prepareArtifacts() {
  const aReady = existsSync(aSetup);
  let bReady = false;
  if (existsSync(bDir)) {
    try {
      const found = readAppB();
      bReady = existsSync(found.signature);
      if (bReady) appB = found;
    } catch {
      bReady = false;
    }
  }
  if (aReady && bReady && existsSync(bWrongSignature)) {
    console.log(`Reusing app A, app B and both signatures from ${work}.`);
    return;
  }
  ensureKeys();
  if (!aReady) {
    copyBuild("0.1.0", build("0.1.0"), { setup: true });
    expect(existsSync(aSetup), `the 0.1.0 setup was not preserved at ${aSetup}.`);
  }
  if (!bReady) {
    rmSync(bDir, { recursive: true, force: true });
    copyBuild("0.1.1", build("0.1.1"), { artifact: true });
    appB = readAppB();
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
    if (state.archive && pathname === `/${appB.name}`) {
      response.writeHead(200, { "Content-Type": "application/octet-stream", "Content-Length": state.archive.length });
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
    url: `http://127.0.0.1:${updateServer.port}/${encodeURIComponent(appB.name)}`,
    target,
  });
}
/** The file the app's service publishes its URL, token and pid in, inside this case's data folder. */
function serviceHandle(environment) {
  return join(environment.ORBYN_DATA_DIR, "service.json");
}
function readService(sandbox, environment) {
  const handle = serviceHandle(environment);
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
  environments.push(environment);
  return environment;
}
function processTable() {
  try {
    // Each process is one line: a command line that spans lines would otherwise split a row in two.
    // The parent is kept as well, because the service handle names the `orbynd` process the app
    // spawns, so its parent is what ties that handle to the launch (see `serviceOfChild`).
    const table = powershell("Get-CimInstance Win32_Process | ForEach-Object { [string]$_.ProcessId + [char]9 + [string]$_.ParentProcessId + [char]9 + (([string]$_.CommandLine) -replace '\\s+', ' ') }");
    // Split on CRLF: PowerShell ends every line with `\r\n`, and a pattern anchored with `$` cannot
    // match a line that still carries its `\r`, which left this table holding only the odd row.
    return table.split(/\r?\n/).map((line) => /^\s*(\d+)\t(\d+)\t(.*)$/.exec(line)).filter(Boolean)
      .map((match) => ({ pid: Number(match[1]), parent: Number(match[2]), command: match[3].trim() }))
      .filter(({ pid }) => pid !== process.pid);
  } catch {
    return [];
  }
}
function pidsUnder(sandbox) {
  return processTable().filter(({ command }) => command.includes(sandbox)).map(({ pid }) => pid);
}
/**
 * Processes running `exe`, by full path.
 *
 * Never by bare binary name: the real Orbyn install runs the same `orbyn-engineering.exe`, and this
 * machine may have it open. Only the copy under a throwaway install directory is the harness's.
 */
function appPids(exe) {
  if (!exe) return [];
  const wanted = exe.toLowerCase();
  return processTable().filter(({ command }) => command.toLowerCase().includes(wanted)).map(({ pid }) => pid);
}
async function killUnder(sandbox) {
  // A close first, then the tree kill: the app stops its service on its own where it can.
  for (const force of [false, true]) {
    const pids = pidsUnder(sandbox);
    if (pids.length === 0) return;
    for (const pid of pids) taskkill(pid, force);
    await delay(force ? 500 : 1000);
  }
}
async function stopApp(run) {
  if (run.child?.running) {
    taskkill(run.child.pid, false);
    await Promise.race([run.child.exited, delay(10_000)]);
  }
  for (const pid of appPids(run.exe)) taskkill(pid, true);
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
/**
 * The handle of the service this case's child started, or null while there is none yet.
 *
 * `service.json` names the `orbynd` process, which the desktop app spawns as its direct child
 * (`desktop/src-tauri/src/core_process.rs`), so the handle's pid is the service's, not the app's:
 * the handle is this case's only while that pid is live and its parent is the child just launched.
 * With the removal of any earlier handle before the launch, this is what makes a case witness the
 * relaunch instead of answering from an instance an earlier case left running.
 */
function serviceOfChild(run) {
  const service = readService(run.sandbox, run.environment);
  const pid = Number(service?.pid);
  if (!Number.isInteger(pid)) return null;
  const table = processTable();
  const row = table.find((entry) => entry.pid === pid);
  if (!row) return null;
  return pid === run.child.pid || row.parent === run.child.pid ? service : null;
}
async function waitForService(run) {
  try {
    return await until(startLimitMs, "the app never started its service", () => {
      if (!run.child.running) throw new Error(`the app exited during startup.\n${run.child.tail()}`);
      return serviceOfChild(run);
    });
  } catch (error) {
    // A rejection that timed out is reported with the handle that was there, so a stale one names
    // itself instead of only the elapsed limit.
    if (!error.message.startsWith("timed out:")) throw error;
    const seen = readService(run.sandbox, run.environment);
    const what = seen
      ? `service.json names pid ${seen.pid ?? "nothing"}, while the launched app is pid ${run.child.pid}`
      : `no service.json in ${serviceHandle(run.environment)}`;
    throw new Error(`${error.message}: ${what}.`);
  }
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
  updateServer.setManifest(manifestFor("0.1.0", readFileSync(appB.signature, "utf8")));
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
  updateServer.setManifest(manifestFor("0.1.1", readFileSync(appB.signature, "utf8")));
  const found = await checkUntilAvailable(run, "0.1.1");
  const settled = await downloadUntilSettled(run, found.app);
  if (settled.app.phase !== "ready") throw new Error(`the download was refused: ${settled.app.update_error ?? "no ready update"}.`);
  const oldPid = run.child.pid;
  // The running instance's service pid, read before the handover: the restarted app writes its own, and
  // that difference is what says the app came back rather than an older service still answering.
  const beforeApply = readService(run.sandbox, run.environment);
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
  // The plugin runs the NSIS setup and exits itself, so a zero exit is the handover to the installer;
  // a crash or a refused install would leave another code here.
  expect(exited.code === 0, `the old process exited with ${exited.code ?? exited.signal}, not the updater's own exit.`);
  // The installer is a separate process the app only started: wait for the program on disk it replaces,
  // then for the entry the installer rewrites, so both the file and the installed state say 0.1.1.
  await until(installLimitMs, "the installed app to report 0.1.1", () => (namesVersion(fileVersion(run.exe), "0.1.1") ? true : null));
  await until(installLimitMs, "the uninstall entry to report 0.1.1", () => (namesVersion(uninstallEntry()?.version, "0.1.1") ? true : null));
  // /api/info reports the sidecar service's own crate version, not the shell's, so it cannot show 0.1.1
  // here: the proof is the installed executable's version resource plus a new app instance whose service
  // answers from the sandbox. The instance is identified by its service's pid in `service.json`, not by
  // a process-table match: the installer restarts the app itself, and that copy can vanish from the
  // table before a poll sees it while its start already rewrote `service.json` (the tracker's phases
  // tellingly move to `idle`, which only a fresh instance reports).
  let relaunched = null;
  try {
    relaunched = await until(updateLimitMs, "a relaunched app whose service answers", async () => {
      const service = readService(run.sandbox, run.environment);
      if (!service || service.pid === beforeApply?.pid) return null;
      run.service = service;
      return tryInfo(run);
    });
  } catch (error) {
    if (error.message.startsWith("timed out:") && error.message.includes("relaunched")) {
      throw new Error(`${error.message}. ${relaunchReport(run, oldPid)}`);
    }
    throw error;
  }
  const running = appPids(run.exe).filter((pid) => pid !== oldPid).length > 0 ? ", its process visible" : "";
  return `installed 0.1.1 (executable and uninstall entry) and relaunched as service pid ${run.service.pid}${running}; service answered (reports its own crate version ${serviceVersion(relaunched)})`;
}
/**
 * What the machine looks like after an update that did not come back, so a failure names the reason.
 *
 * The installer restarts the app itself, so when no process answers there are three possibilities and
 * this reports which: the program on disk never changed, no process of it is running, or one is running
 * without a service answering from the sandbox (its environment did not reach the restart).
 */
function relaunchReport(run, oldPid) {
  const onDisk = fileVersion(run.exe);
  // Only this install directory: the repository path also contains the product's name.
  const processes = processTable().filter(({ command }) => command.includes(run.directory));
  const listing = processes.length
    ? processes.map(({ pid, command }) => `${pid}: ${command.slice(0, 160)}`).join("; ")
    : "none";
  const service = readService(run.sandbox, run.environment);
  return `installed program reports ${onDisk ?? "nothing"} (wanted 0.1.1), old pid ${oldPid}, `
    + `phases ${run.tracker?.format() ?? "none"}, `
    + `processes running from ${run.directory}: ${listing}, sandbox service.json: ${service ? `present at ${service.url}` : "absent"}.`;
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
  expect(namesVersion(fileVersion(run.exe), "0.1.0"), `the ${name} update changed the installed version to ${fileVersion(run.exe) ?? "nothing"}.`);
  const info = await until(30_000, "/api/info after the refused update", () => tryInfo(run));
  expect(serviceVersion(info) === "0.1.0", `the service reports ${serviceVersion(info)}, not 0.1.0.`);
  return `refused before ready with "${settled.app.update_error}"; installed 0.1.0`;
}
function caseWrongKey(run) {
  return refusedCase(run, "0.1.1", readFileSync(bWrongSignature, "utf8"), "wrong-key", isSignatureRejection, "a signature or key mismatch");
}
function caseVersionBinding(run) {
  return refusedCase(run, "0.1.2", readFileSync(appB.signature, "utf8"), "mismatched version binding", (message) => isVersionBindingRejection(message, "0.1.1", "0.1.2"), "the signed 0.1.1 against the announced 0.1.2");
}
/** The version resource of a Windows executable, or undefined while it is being replaced. */
function fileVersion(exe) {
  if (!existsSync(exe)) return undefined;
  try {
    return powershell(`(Get-Item -LiteralPath '${exe.replace(/'/g, "''")}').VersionInfo.FileVersion`) || undefined;
  } catch {
    return undefined;
  }
}
/** The uninstall entry this harness's throwaway product name owns, or null before the first install. */
function uninstallEntry() {
  try {
    const text = execFileSync("reg.exe", ["query", `${uninstallKey}\\${productName}`], {
      encoding: "utf8", stdio: ["ignore", "pipe", "ignore"],
    });
    const value = (name) => new RegExp(`\\b${name}\\s+REG_SZ\\s+(.+)`).exec(text)?.[1]?.trim().replace(/^"|"$/g, "");
    const entry = { location: value("InstallLocation"), binary: value("MainBinaryName"), version: value("DisplayVersion"), publisher: value("Publisher") };
    // Kept, because the key that remembers the directory has to go after the entry itself is gone.
    if (entry.publisher) publisher = entry.publisher;
    return entry;
  } catch {
    return null;
  }
}
/**
 * Forgets everything the installer remembers about this product.
 *
 * Two records outlive the files: the uninstall entry, and the directory it remembers under
 * `HKCU\Software\<publisher>\<product>` that a later silent install reuses instead of the directory it
 * is given. A leftover entry makes a silent setup exit 0 without installing anything, and the
 * remembered directory would put every case in the first case's sandbox (both probed), so both go
 * before each install and after the last. The product name is this harness's own throwaway one, so
 * only our records are touched.
 */
async function forgetInstallation() {
  uninstallEntry();
  try {
    execFileSync("reg.exe", ["delete", `${uninstallKey}\\${productName}`, "/f"], { stdio: "ignore" });
  } catch {
    // Not there: nothing to forget.
  }
  if (publisher) {
    try {
      execFileSync("reg.exe", ["delete", `HKCU\\Software\\${publisher}\\${productName}`, "/f"], { stdio: "ignore" });
    } catch {
      // Not there either.
    }
  }
  await until(10_000, "the uninstall entry to disappear", () => (uninstallEntry() ? null : true)).catch(() => {});
}
/** The sidecar executables the bundle ships beside the app, so they are never mistaken for it. */
function sidecarNames() {
  try {
    const config = JSON.parse(readFileSync(join(desktop, "src-tauri/tauri.conf.json"), "utf8"));
    return new Set((config.bundle?.externalBin ?? []).map((path) => `${path.split("/").pop()}.exe`.toLowerCase()));
  } catch {
    return new Set();
  }
}
/** The app itself in an install directory: Tauri's binary name, never the uninstaller or a sidecar. */
function programIn(directory) {
  if (!directory || !existsSync(directory)) return null;
  const skip = sidecarNames();
  skip.add("uninstall.exe");
  const found = readdirSync(directory).filter((name) => name.toLowerCase().endsWith(".exe") && !skip.has(name.toLowerCase()));
  return found.length === 1 ? found[0] : null;
}
async function stopProduct(directory) {
  // Anything running out of this install directory: the app, its service and its host all sit there,
  // so one path match stops the case without touching the real Orbyn install.
  if (directory) {
    for (const { pid, command } of processTable()) {
      if (command.includes(directory)) taskkill(pid, true);
    }
  }
  await delay(500);
}
/**
 * Installs app A, the 0.1.0 build, into `directory` and returns what it installed.
 *
 * `/S` with `/D=` pins the directory, so every case owns its copy and the update can only replace that
 * copy; NSIS requires the two as the last, unquoted arguments (see `workRoot`).
 */
async function installAppA(environment, directory) {
  stage("(e) install app A 0.1.0 with the NSIS setup, silently");
  expect(!directory.includes(" "), `the case install directory ${directory} has a space, which NSIS /D= cannot take.`);
  try {
    execFileSync(aSetup, ["/S", `/D=${directory}`], { env: environment, cwd: work, stdio: "inherit" });
  } catch (error) {
    throw new Error(`the 0.1.0 NSIS setup failed: ${error.message}`);
  }
  // Silent NSIS returns when it has run, not when the last file is in place, so wait for the install.
  const binary = await until(installLimitMs, `the 0.1.0 setup to install into ${directory}`, () => programIn(directory));
  const exe = join(directory, binary);
  await until(installLimitMs, "the installed program to report 0.1.0", () => (namesVersion(fileVersion(exe), "0.1.0") ? true : null));
  return { directory, exe };
}
/** Takes this case's app off the machine: stops it and its service, then runs the uninstaller. */
async function uninstallApp(directory, environment) {
  await stopProduct(directory);
  const uninstaller = join(directory, "uninstall.exe");
  if (existsSync(uninstaller)) {
    try {
      execFileSync(uninstaller, ["/S"], { env: environment, cwd: work, stdio: "ignore" });
      await until(60_000, `${directory} to disappear`, () => (existsSync(directory) ? null : true)).catch(() => {});
    } catch (error) {
      console.warn(`Running ${uninstaller}: ${error.message}`);
    }
  }
  // The uninstaller removes its own records; a directory it could not remove is finished here.
  rmSync(directory, { recursive: true, force: true, maxRetries: 5, retryDelay: 500 });
  await forgetInstallation();
}

async function runCase(index, name, scenario) {
  stage(`(e)/(f) case ${index}: ${name}`);
  const sandbox = join(sandboxRoot, `case-${index}`);
  // Each case owns the copy it launches, so it owns the copy the update replaces: nothing one case
  // installs, updates or leaves running can reach another.
  const directory = join(sandbox, "installed");
  await killUnder(sandbox);
  rmSync(sandbox, { recursive: true, force: true });
  mkdirSync(sandbox, { recursive: true });
  const environment = sandboxEnvironment(sandbox);
  // An elevated NSIS relaunch uses the user profile environment, not this process, so the sandbox
  // ORBYN_* variables are handed through the user profile for the case and restored below.
  if (elevated) console.log("Elevated Windows runner: passing this case's sandbox ORBYN_* variables through the user profile for the NSIS relaunch.");
  const execute = () => runInstalledCase({ sandbox, environment, directory, index, name, scenario });
  if (!elevated) return execute();
  return withRelaunchEnvironment(readUserOrbyEnv, replaceUserOrbyEnv, relaunchUserEnv(environment), execute);
}

async function runInstalledCase({ sandbox, environment, directory, index, name, scenario }) {
  // The directory is known before the install starts, so the finalizer can clean up a case whose
  // installation threw, which never reaches the `run.exe` assignment below.
  const run = { sandbox, environment, directory, exe: null, child: null, tracker: null };
  const track = tracker();
  run.tracker = track;
  try {
    await forgetInstallation();
    const installed = await installAppA(environment, directory);
    run.exe = installed.exe;
    // A silent NSIS install can finish by starting the app: stop whatever it started, so the case
    // launches the build itself and owns the process it later watches exit.
    await stopProduct(run.directory);
    // The case proves a relaunch, so the service that answers must be the one this launch starts:
    // an earlier instance's handle still in this folder is removed here, where it cannot answer,
    // and `waitForService` also refuses a handle whose pid this child did not spawn.
    rmSync(serviceHandle(environment), { force: true });
    console.log(`Installed app A into ${run.exe}.`);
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
    if (keep) {
      // The processes are stopped just above; only the copy on disk stays, for a person to look at.
      // The shared registry entry still goes, because a leftover one makes the next silent setup
      // exit 0 without installing anything (`forgetInstallation`).
      await forgetInstallation();
      console.log(`Kept the installed app in ${run.directory}, as asked with --keep.`);
    } else {
      // Each case installs its own 0.1.0, so the copy this case updated is removed before the next.
      await uninstallApp(run.directory, environment);
    }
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
  updateServer.setArchive(readFileSync(appB.path));
  updateServer.setManifest(manifestFor("0.1.0", readFileSync(appB.signature, "utf8")));
  console.log(`Serving latest.json for ${target}; updater artifact ${appB.name}.`);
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
    // Only --keep leaves the app installed, for a person to look at; a reused work directory still
    // cleans the machine, since its purpose is to skip the builds, not the uninstall. A case removes
    // its own copy, so this only finishes what a failed run left behind.
    if (keep) {
      console.log("Keeping the installed app, as asked with --keep.");
    } else {
      const cases = existsSync(sandboxRoot) ? readdirSync(sandboxRoot).filter((name) => name.startsWith("case-")) : [];
      for (const name of cases) {
        const directory = join(sandboxRoot, name, "installed");
        if (existsSync(directory)) await uninstallApp(directory, environments[0] ?? process.env);
      }
      await forgetInstallation();
    }
  } catch (error) {
    console.warn(`Removing the test app: ${error.message}`);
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