// Drives the real desktop updater end to end on macOS arm64 with a throwaway minisign
// key pair and a loopback update server. It never reads or writes the release key,
// endpoint or environment; every secret is generated under a temporary work directory.
// Usage: node scripts/updater-e2e-macos.mjs [--keep] [--reuse <workdir>]
import { execFileSync } from "node:child_process";
import {
  cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { smokeAppEnvironment } from "./smoke-app-environment.mjs";
import {
  START_LIMIT_MS, UPDATE_LIMIT_MS, checkNoUpdate, checkUntilAvailable, createRefusedCases, createRunner,
  downloadUntilSettled, expect, launch, parseUpdaterE2eArgs, readService, request, stage, startUpdateServer,
  tracker, tryInfo, tryStatus, until,
} from "./updater/e2e-common.mjs";
import { executableName, latestManifest, readPlistString, serviceVersion, shortVersion } from "./updater-e2e-lib.mjs";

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
const { keep, reuse } = parseUpdaterE2eArgs(process.argv.slice(2), "scripts/updater-e2e-macos.mjs");
const run = createRunner(desktop);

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
function manifestFor(version, signature) {
  return latestManifest({
    version,
    notes: `Throwaway updater e2e release ${version}.`,
    pubDate: new Date().toISOString(),
    signature,
    url: `http://127.0.0.1:${updateServer.port}/${encodeURIComponent(archiveName)}`,
  });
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
async function waitForService(run) {
  return until(START_LIMIT_MS, "the app never started its service", () => {
    if (!run.child.running) throw new Error(`the app exited during startup.\n${run.child.tail()}`);
    return readService(run.environment);
  });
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
  const info = await until(UPDATE_LIMIT_MS, "a relaunched app whose service answers", async () => {
    if (!appPids(run).some((pid) => pid !== oldPid)) return null;
    return tryInfo(run);
  });
  return `installed 0.1.1 and relaunched; service answered (reports its own crate version ${serviceVersion(info)})`;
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
  updateServer = await startUpdateServer({ contentType: "application/gzip" });
  await prepareArtifacts();
  stage("(d) serve latest.json and app B from the loopback server");
  updateServer.setArchive(readFileSync(bArchive), archiveName);
  updateServer.setManifest(manifestFor("0.1.0", readFileSync(bSignature, "utf8")));
  console.log(`Serving latest.json for darwin-aarch64; archive ${archiveName}.`);
  const { caseWrongKey, caseVersionBinding } = createRefusedCases({
    updateServer,
    manifestFor,
    getSignature: () => readFileSync(bSignature, "utf8"),
    getWrongSignature: () => readFileSync(bWrongSignature, "utf8"),
    assertStillInstalled: (run, name) => {
      expect(versionOf(run.appPath) === "0.1.0", `the ${name} update changed the installed version to ${versionOf(run.appPath)}.`);
    },
  });
  await runCase(1, "happy path", caseHappy);
  await runCase(2, "wrong key", caseWrongKey);
  await runCase(3, "version binding", caseVersionBinding);
  await runCase(4, "no update", (run) => checkNoUpdate(run, { updateServer, manifest: manifestFor("0.1.0", readFileSync(bSignature, "utf8")) }));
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
