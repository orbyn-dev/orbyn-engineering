import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

// The per-binary entitlement contract for macOS: orbyn-engine-host is signed with
// engine-host/entitlements.plist, the main app bundle is signed with desktop/src-tauri/entitlements.plist
// (audio-input only for Microphone under hardened runtime), and the other sidecars keep the default
// hardened runtime with no entitlements. The signing scripts themselves need a Mac and real codesign,
// so sign-macos-release.test.mjs and check-macos-entitlements.test.mjs skip everywhere else; these read
// the shipped files, so a plist, a config or a release check that drifts away from the contract fails on
// Linux and Windows too, where the release job never runs.
const root = join(dirname(fileURLToPath(import.meta.url)), "..");
// A Windows checkout may write these files with CRLF; the assertions below are about their contents.
const read = (...parts) => readFileSync(join(root, ...parts), "utf8").replaceAll("\r\n", "\n");

// The engine host's set, from engine-host/README.md: V8 needs the first two to compile and run its JIT, and
// the third lets the Node runtime it injects load code that was not signed with the same team.
const JIT = "com.apple.security.cs.allow-jit";
const MEMORY = "com.apple.security.cs.allow-unsigned-executable-memory";
const LIBRARY = "com.apple.security.cs.disable-library-validation";
const AUDIO_INPUT = "com.apple.security.device.audio-input";
const HOST_KEYS = [JIT, MEMORY, LIBRARY].sort();
const APP_KEYS = [AUDIO_INPUT];

/** The plist's keys and boolean values, read from its text: enough for this file, with no parser dependency. */
function plistBooleans(...parts) {
  const text = read(...parts);
  const keys = [...text.matchAll(/<key>([^<]+)<\/key>/g)].map((match) => match[1]);
  const entries = Object.fromEntries(
    [...text.matchAll(/<key>([^<]+)<\/key>\s*<(true|false)\s*\/>/g)].map((match) => [match[1], match[2] === "true"]),
  );
  assert.deepEqual(Object.keys(entries), keys, "every entitlement in the plist must be a boolean");
  return entries;
}

test("the host's entitlements are exactly its three keys, all true", () => {
  const entries = plistBooleans("engine-host", "entitlements.plist");
  assert.deepEqual(Object.keys(entries).sort(), HOST_KEYS);
  for (const [key, value] of Object.entries(entries)) assert.equal(value, true, key);
});

test("the main app's entitlements are only audio-input, true", () => {
  const entries = plistBooleans("desktop", "src-tauri", "entitlements.plist");
  assert.deepEqual(Object.keys(entries).sort(), APP_KEYS);
  assert.equal(entries[AUDIO_INPUT], true);
});

test("the app declares no bundle-wide entitlements file and keeps the hardened runtime", () => {
  const config = JSON.parse(read("desktop", "src-tauri", "tauri.conf.json"));
  // Tauri applies bundle.macOS.entitlements to the app and to every sidecar, so a file there would stamp
  // entitlements onto orbynd and orbyn as well. The release signer applies entitlements per binary instead.
  assert.equal(
    config.bundle.macOS.entitlements,
    undefined,
    "bundle.macOS.entitlements is set again, so sidecars would inherit bundle-wide entitlements",
  );
  assert.equal(config.bundle.macOS.hardenedRuntime, true, "the app keeps the default hardened runtime");
});

test("the release signer gives the host plist to the host and the app plist to the app bundle only", () => {
  const signer = read("scripts", "sign-macos-release.sh");
  const entitled = signer.split("\n").filter((line) => line.includes("--entitlements"));
  assert.equal(entitled.length, 2, "only the engine host and the main app bundle are signed with entitlements");

  const hostLine = entitled.find((line) => line.includes('"$host"'));
  assert.ok(hostLine, "a sign_file line entitles the engine host");
  const [, hostReference] =
    hostLine.match(/^\s*sign_file --entitlements "\$\(dirname "\$0"\)\/([^"]+)" "\$host"$/) ?? [];
  assert.ok(hostReference, `the host plist goes to the host in a sign_file call, not: ${hostLine}`);
  assert.equal(hostReference, "../engine-host/entitlements.plist", "the signer names the host's plist");
  assert.doesNotThrow(() => read("scripts", hostReference), "the host plist the signer names exists");

  const appLine = entitled.find((line) => line.includes('"$app"'));
  assert.ok(appLine, "a codesign line entitles the main app bundle");
  const [, appReference] =
    appLine.match(/^\s*codesign "\$\{codesign_args\[@\]\}" --entitlements "\$\(dirname "\$0"\)\/([^"]+)" "\$app"$/) ?? [];
  assert.ok(appReference, `the app plist goes to the app bundle in step d, not: ${appLine}`);
  assert.equal(appReference, "../desktop/src-tauri/entitlements.plist", "the signer names the main app's plist");
  assert.doesNotThrow(() => read("scripts", appReference), "the main app plist the signer names exists");

  assert.ok(!signer.includes("Resources/deepseek"), "no bundled DeepSeek runtime is signed");
  assert.match(
    signer,
    /^host="\$app\/Contents\/MacOS\/orbyn-engine-host"$/m,
    "the binary the signer entitles is the one the bundle carries",
  );
});

test("the release check allows the host and main app exactly the keys their plists carry", () => {
  const check = read("scripts", "check-macos-entitlements.sh");
  const [, hostAllowed] = check.match(/^host_allowed="([^"]*)"$/m) ?? [];
  assert.ok(hostAllowed, "the check lists the host's allowed entitlements");
  assert.deepEqual(hostAllowed.split(/\s+/).sort(), Object.keys(plistBooleans("engine-host", "entitlements.plist")).sort());

  const [, appAllowed] = check.match(/^app_allowed="([^"]*)"$/m) ?? [];
  assert.ok(appAllowed, "the check lists the main app's allowed entitlements");
  assert.deepEqual(
    appAllowed.split(/\s+/).sort(),
    Object.keys(plistBooleans("desktop", "src-tauri", "entitlements.plist")).sort(),
  );

  // The guarded assignments, so moving an allowed set to another binary's branch fails here.
  assert.equal(
    (check.match(/if \[ "\$name" = "orbyn-engine-host" \]; then\s+allowed="\$host_allowed"/g) ?? []).length,
    1,
    "only the host branch is allowed the host entitlements set",
  );
  assert.equal(
    (check.match(/elif \[ -n "\$main_executable" \] && \[ "\$file" = "\$app\/Contents\/MacOS\/\$main_executable" \]; then\s+allowed="\$app_allowed"/g) ?? []).length,
    1,
    "only the main app executable path branch is allowed the app entitlements set",
  );
  assert.ok(!check.includes("Resources/deepseek"), "no bundled DeepSeek runtime is checked");
  // Every assignment that mentions host_allowed or app_allowed, so a widened set fails here as well.
  assert.deepEqual(
    check.match(/allowed="[^"]*host_allowed[^"]*"/g) ?? [],
    ['allowed="$host_allowed"'],
    "only the host's branch is given the host's allowed set, unchanged",
  );
  assert.deepEqual(
    check.match(/allowed="[^"]*app_allowed[^"]*"/g) ?? [],
    ['allowed="$app_allowed"'],
    "only the main app's branch is given the main app's allowed set, unchanged",
  );
});

test("release packaging ships no bundled DeepSeek runtime", () => {
  const config = JSON.parse(read("desktop", "src-tauri", "tauri.conf.json"));
  assert.equal(config.bundle.resources["../../build/deepseek"], undefined);
  const prepare = read("scripts", "prepare-bundle.mjs");
  for (const word of ["build/deepseek", "deepseek-runtime", "ORBYN_REQUIRE_DEEPSEEK"]) {
    assert.ok(!prepare.includes(word), `prepare-bundle.mjs still names ${word}`);
  }
  const pack = read("scripts", "pack-cli.mjs");
  for (const word of ["deepseek", "ORBYN_REQUIRE_DEEPSEEK"]) {
    assert.ok(!pack.includes(word), `pack-cli.mjs still names ${word}`);
  }
  const release = read(".github", "workflows", "release.yml");
  for (const word of ["deepseek-runtime-build", "scripts/deepseek", "ORBYN_REQUIRE_DEEPSEEK", "DEEPSEEK_RUNTIME_DIR"]) {
    assert.ok(!release.includes(word), `release.yml still names ${word}`);
  }
  const ci = read(".github", "workflows", "ci.yml");
  assert.ok(!ci.includes("scripts/deepseek"), "ci.yml no longer runs the bundled runtime scripts");
  for (const installer of ["install.sh", "install.ps1"]) {
    assert.ok(!read("scripts", installer).includes("deepseek"), `${installer} still checks for a runtime`);
  }
});

// The release wiring that must not ship (#2418). With the pinned Tauri CLI, `tauri build --bundles app,dmg` and a
// later `tauri bundle --bundles dmg` delete and recreate the .app, and Tauri signs it with no entitlements, so a
// sign-macos-release.sh step in between (or after a single app,dmg build) is silently undone: the seal verifies and
// the engine host crashes at launch. A job that runs the signer may therefore only build the app, with updater
// artifacts off; the dmg and the updater archive have to be made from the signed app by other means.
/**
 * The problems with how a workflow's jobs combine the signer with `tauri build` / `tauri bundle`. A job that does
 * not call the signer is not looked at; any job that calls `sign-macos-release.sh` (such as `package-macos`) must
 * only invoke `tauri build --bundles app` with `createUpdaterArtifacts: false`.
 * @param {string} workflow the workflow's YAML text
 * @returns {string[]} one message per offending command, naming its job
 */
function signerBuildProblems(workflow) {
  const lines = workflow.replaceAll(/\\\n\s*/g, " ").split("\n").filter((line) => !/^\s*#/.test(line));
  const jobs = new Map();
  let job;
  let inJobs = false;
  let jobIndent; // the indentation of the first key under `jobs:`; deeper lines belong to that job
  for (const line of lines) {
    if (/^\S/.test(line)) {
      inJobs = /^jobs:\s*$/.test(line);
      jobIndent = undefined;
      continue;
    }
    if (!inJobs) continue;
    const key = line.match(/^( +)[\w-]+:\s*$/);
    if (key && (jobIndent === undefined || key[1].length === jobIndent)) {
      jobIndent = key[1].length;
      jobs.set((job = line.trim().slice(0, -1)), []);
    } else if (job) jobs.get(job).push(line);
  }
  const problems = [];
  for (const [name, body] of jobs) {
    if (!body.some((line) => line.includes("sign-macos-release.sh"))) continue;
    // A run line may chain several commands (`a && b; c`), so each one is looked at on its own.
    const commands = body.flatMap((line) => line.split(/&&|\|\||;/)).filter((command) => /\btauri\s+(build|bundle)\b/.test(command));
    for (const command of commands) {
      const [, bundles] = command.match(/--bundles\s+(\S+)/) ?? [];
      // An expression such as ${{ matrix.bundles }} cannot be resolved here, so it counts as not `app`.
      if (bundles !== "app") problems.push(`${name}: bundles ${bundles ?? "(default)"} recreates the signed app: ${command.trim()}`);
      // Only an explicit `false` turns the updater archive off; whitespace around the colon does not matter.
      const [, updater] = command.match(/createUpdaterArtifacts"?\s*:\s*"?(\w+)/) ?? [];
      if (updater !== undefined && updater !== "false") {
        problems.push(`${name}: the updater archive would be made from the unsigned app: ${command.trim()}`);
      }
    }
  }
  return problems;
}

const signerJob = (...steps) =>
  `jobs:\n  package:\n    runs-on: macos-15\n    steps:\n${steps.map((run) => `      - run: ${run}`).join("\n")}\n`;
const APP = "npx tauri build --bundles app";
const DMG = "npx tauri bundle --bundles dmg";
const SIGNER = 'scripts/sign-macos-release.sh --identity "$ID" app';

test("release.yml does not wire the signer between Tauri builds that recreate the app", () => {
  assert.deepEqual(signerBuildProblems(read(".github", "workflows", "release.yml")), []);
});

test("the guard rejects a signer step between an app build and a dmg build", () => {
  const problems = signerBuildProblems(signerJob(APP, SIGNER, DMG));
  assert.equal(problems.length, 1);
  assert.match(problems[0], /^package: bundles dmg /);
});

test("the guard rejects a single app,dmg build followed by the signer", () => {
  const problems = signerBuildProblems(signerJob("npx tauri build --bundles app,dmg \\\n  --target x", SIGNER));
  assert.equal(problems.length, 1);
  assert.match(problems[0], /^package: bundles app,dmg /);
});

test("the guard rejects a bundle list it cannot resolve, a default build and a build with updater files", () => {
  assert.equal(signerBuildProblems(signerJob("npx tauri build --bundles ${{ matrix.bundles }}", SIGNER)).length, 1);
  assert.equal(signerBuildProblems(signerJob(SIGNER, "npx tauri build")).length, 1);
  assert.equal(signerBuildProblems(signerJob(`${APP} --config '{"bundle":{"createUpdaterArtifacts":true}}'`, SIGNER)).length, 1);
});

test("the guard allows an app-only build with the signer and any dmg build in a job without the signer", () => {
  assert.deepEqual(signerBuildProblems(signerJob(`${APP} --config '{"bundle":{"createUpdaterArtifacts":false}}'`, SIGNER, "hdiutil create x.dmg")), []);
  assert.deepEqual(signerBuildProblems(signerJob("npx tauri build --bundles app,dmg")), []);
});

test("the guard reads jobs at any indentation, every command of a chained step and a spaced updater value", () => {
  const wide = `jobs:\n    package:\n        runs-on: macos-15\n        steps:\n          - run: ${APP}\n          - run: ${SIGNER}\n          - run: ${DMG}\n`;
  assert.equal(signerBuildProblems(wide).length, 1);
  const problems = signerBuildProblems(signerJob(`${APP} && ${SIGNER} && ${DMG}`));
  assert.equal(problems.length, 1);
  assert.match(problems[0], /bundles dmg /);
  assert.deepEqual(signerBuildProblems(signerJob(`${APP} --config '{"bundle":{"createUpdaterArtifacts": false}}'`, SIGNER)), []);
  assert.equal(signerBuildProblems(signerJob(`${APP} --config '{"bundle":{"createUpdaterArtifacts": true}}'`, SIGNER)).length, 1);
});

/**
 * The text of a named step, from its `- name:` line to the next step at the same indentation.
 * @param {string} workflow the workflow's YAML text
 * @param {string} name the step name
 * @returns {string|undefined} the step, or undefined when no step carries that name
 */
function stepText(workflow, name) {
  const lines = workflow.replaceAll("\r\n", "\n").split("\n");
  const head = lines.findIndex((line) => /^\s*- name: /.test(line) && line.trim() === `- name: ${name}`);
  if (head < 0) return undefined;
  const indent = lines[head].search(/\S/);
  const step = [lines[head]];
  for (const line of lines.slice(head + 1)) {
    if (line.search(/\S/) === indent && line.trimStart().startsWith("- ")) break;
    step.push(line);
  }
  return step.join("\n");
}

// The split macOS release pipeline (#2418, #877): package-macos fails fast if Apple signing secrets
// are only partially configured, builds the .app alone (createUpdaterArtifacts: false), imports the
// Developer ID certificate into a temporary keychain (always cleaned up), runs scripts/sign-macos-release.sh
// per binary, notarizes and staples the .app, then packages the .dmg (scripts/pack-macos-dmg.sh) and
// updater archive from that signed .app so Tauri never recreates or re-signs it without entitlements.
test("release.yml splits macOS packaging, fails fast on partial Apple secrets, and cleans up the keychain", () => {
  const workflow = read(".github", "workflows", "release.yml");
  const verifySecrets = stepText(workflow, "Verify Apple signing secrets");
  assert.ok(verifySecrets, "release.yml has the fail-fast Apple signing secrets check");
  for (const name of [
    "APPLE_CERTIFICATE",
    "APPLE_CERTIFICATE_PASSWORD",
    "APPLE_SIGNING_IDENTITY",
    "APPLE_ID",
    "APPLE_PASSWORD",
    "APPLE_TEAM_ID",
  ]) {
    assert.match(verifySecrets, new RegExp(`\\b${name}\\b`), `checks ${name}`);
  }
  assert.match(verifySecrets, /^\s*exit 1$/m, "partial Apple secrets fail the job before building");

  const appBuild = stepText(workflow, "Build the macOS app bundle");
  assert.ok(appBuild, "release.yml builds the macOS .app in its own step");
  assert.match(appBuild, /npx tauri build .*--bundles app\b/);
  assert.match(appBuild, /"createUpdaterArtifacts":false/);

  const signStep = stepText(workflow, "Sign macOS app per binary");
  assert.ok(signStep, "release.yml runs the per-binary macOS signer");
  assert.match(signStep, /scripts\/sign-macos-release\.sh --identity "\$APPLE_SIGNING_IDENTITY"/);

  const dmgStep = stepText(workflow, "Pack macOS DMG from the signed app");
  assert.ok(dmgStep, "release.yml packs the DMG from the signed .app");
  assert.match(dmgStep, /scripts\/pack-macos-dmg\.sh/);
  assert.doesNotMatch(dmgStep, /\btauri\s+(build|bundle)\b/);

  const cleanupStep = stepText(workflow, "Clean up temporary signing keychain");
  assert.ok(cleanupStep, "release.yml cleans up the temporary signing keychain");
  assert.match(cleanupStep, /if:\s*always\(\)/);
  assert.match(cleanupStep, /security delete-keychain/);

  // Ordering: fail-fast secrets check -> app build -> keychain import -> per-binary sign -> notarize -> DMG pack -> verify.
  const idxVerify = workflow.indexOf("Verify Apple signing secrets");
  const idxBuild = workflow.indexOf("Build the macOS app bundle");
  const idxImport = workflow.indexOf("Import Developer ID certificate");
  const idxSign = workflow.indexOf("Sign macOS app per binary");
  const idxNotarize = workflow.indexOf("Notarize and staple macOS app");
  const idxDmg = workflow.indexOf("Pack macOS DMG from the signed app");
  const idxSeal = workflow.indexOf("Verify the macOS bundle seal");
  assert.ok(idxVerify < idxBuild, "secret check comes before app build");
  assert.ok(idxBuild < idxImport, "app build comes before keychain import");
  assert.ok(idxImport < idxSign, "keychain import comes before per-binary signing");
  assert.ok(idxSign < idxNotarize, "per-binary signing comes before notarization");
  assert.ok(idxNotarize < idxDmg, "notarization comes before DMG packing");
  assert.ok(idxDmg < idxSeal, "DMG packing comes before bundle seal verification");
});

test("the step reader finds a named step and stops at the next one", () => {
  assert.equal(stepText("jobs:\n  package:\n    steps:\n      - run: echo hi\n", "Refuse a Developer ID build"), undefined);
  const workflow = "jobs:\n  package:\n    steps:\n      - name: Refuse a Developer ID build\n        run: exit 1\n      - run: echo hi\n";
  assert.equal(stepText(workflow, "Refuse a Developer ID build"), "      - name: Refuse a Developer ID build\n        run: exit 1");
});
