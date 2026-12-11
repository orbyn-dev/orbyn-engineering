import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

// The per-binary entitlement contract for macOS: only orbyn-engine-host is signed with
// engine-host/entitlements.plist, and the app and the other sidecars keep the default hardened runtime with
// no entitlements. The signing scripts themselves need a Mac and real codesign, so sign-macos-release.test.mjs
// and check-macos-entitlements.test.mjs skip everywhere else; these read the shipped files, so a plist, a
// config or a release check that drifts away from the contract fails on Linux and Windows too, where the
// release job never runs.
const root = join(dirname(fileURLToPath(import.meta.url)), "..");
// A Windows checkout may write these files with CRLF; the assertions below are about their contents.
const read = (...parts) => readFileSync(join(root, ...parts), "utf8").replaceAll("\r\n", "\n");

// The engine host's set, from engine-host/README.md: V8 needs the first two to compile and run its JIT, and
// the third lets the Node runtime it injects load code that was not signed with the same team.
const JIT = "com.apple.security.cs.allow-jit";
const MEMORY = "com.apple.security.cs.allow-unsigned-executable-memory";
const LIBRARY = "com.apple.security.cs.disable-library-validation";
const HOST_KEYS = [JIT, MEMORY, LIBRARY].sort();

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

test("the app declares no bundle-wide entitlements file and keeps the hardened runtime", () => {
  const config = JSON.parse(read("desktop", "src-tauri", "tauri.conf.json"));
  // Tauri applies bundle.macOS.entitlements to the app and to every sidecar, so a file there would give the
  // host's three keys to orbynd, orbyn and the shell as well. The release signer adds them per binary instead.
  assert.equal(
    config.bundle.macOS.entitlements,
    undefined,
    "bundle.macOS.entitlements is set again, so the app and every sidecar would inherit the host's entitlements",
  );
  assert.equal(config.bundle.macOS.hardenedRuntime, true, "the app keeps the default hardened runtime");
});

test("the release signer gives that plist to the host and to no other binary", () => {
  const signer = read("scripts", "sign-macos-release.sh");
  const entitled = signer.split("\n").filter((line) => line.includes("--entitlements"));
  assert.equal(entitled.length, 1, "exactly one binary is signed with an entitlements file");
  // The whole command, so a line that names the plist without signing with it does not pass.
  const [, reference] =
    entitled[0].match(/^\s*sign_file --entitlements "\$\(dirname "\$0"\)\/([^"]+)" "\$host"$/) ?? [];
  assert.ok(reference, `the plist goes to the host in a sign_file call, not: ${entitled[0]}`);
  assert.equal(reference, "../engine-host/entitlements.plist", "the signer names the host's plist");
  assert.doesNotThrow(() => read("scripts", reference), "the plist the signer names exists");
  assert.match(
    signer,
    /^host="\$app\/Contents\/MacOS\/orbyn-engine-host"$/m,
    "the binary the signer entitles is the one the bundle carries",
  );
});

test("the release check allows the host exactly the keys its plist carries", () => {
  const check = read("scripts", "check-macos-entitlements.sh");
  const [, allowed] = check.match(/^host_allowed="([^"]*)"$/m) ?? [];
  assert.ok(allowed, "the check lists the host's allowed entitlements");
  assert.deepEqual(allowed.split(/\s+/).sort(), Object.keys(plistBooleans("engine-host", "entitlements.plist")).sort());
  // The guarded assignment, so moving the allowed set to another binary's branch fails here.
  assert.equal(
    (check.match(/\[ "\$name" = "orbyn-engine-host" \] && allowed="\$host_allowed"/g) ?? []).length,
    1,
    "only the host's branch is allowed an entitlements set",
  );
  // Every assignment that mentions the host's set, so a second binary or a widened set fails here as well.
  assert.deepEqual(
    check.match(/allowed="[^"]*host_allowed[^"]*"/g) ?? [],
    ['allowed="$host_allowed"'],
    "only the host's branch is given the host's allowed set, unchanged",
  );
});

// The release wiring that must not ship (#2418). With the pinned Tauri CLI, `tauri build --bundles app,dmg` and a
// later `tauri bundle --bundles dmg` delete and recreate the .app, and Tauri signs it with no entitlements, so a
// sign-macos-release.sh step in between (or after a single app,dmg build) is silently undone: the seal verifies and
// the engine host crashes at launch. A job that runs the signer may therefore only build the app, with updater
// artifacts off; the dmg and the updater archive have to be made from the signed app by other means.
/**
 * The problems with how a workflow's jobs combine the signer with `tauri build` / `tauri bundle`. A job that does
 * not call the signer is not looked at, so today's workflow, which has no signer step, yields none.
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

// The credential path, refused on purpose until the split in #2418 lands (#877). Tauri signs every binary from
// bundle.macOS.entitlements, which tauri.conf.json no longer sets, so a Developer ID build made by Tauri alone gives
// the engine host no entitlements: it crashes at launch, and verify-macos-release.sh passes it anyway because the
// seal and the notarization ticket are both valid. The job fails before building instead, so the broken build cannot
// be produced. A repository without the Apple secrets is unaffected: the step's condition is false there.
test("release.yml refuses a Developer ID build before it builds", () => {
  const workflow = read(".github", "workflows", "release.yml");
  const step = stepText(workflow, "Refuse a Developer ID build");
  assert.ok(step, "release.yml has the step that refuses a Developer ID build");
  const condition = step.split("\n").find((line) => /^\s*if: /.test(line));
  assert.ok(condition, "the refusal is conditional");
  // Gated on the job env, which carries the secrets: a step `if` cannot read the secrets context.
  assert.doesNotMatch(condition, /secrets\./, "a step if cannot read secrets; the job env carries them");
  assert.match(condition, /runner\.os == 'macOS'/, "the refusal is macOS-only");
  assert.match(condition, /env\.APPLE_SIGNING_IDENTITY != ''/);
  assert.match(condition, /env\.APPLE_CERTIFICATE != ''/);
  assert.match(step, /^\s*exit 1$/m, "the step fails the job, so the broken build is not made");
  assert.match(step, /#877/);
  assert.match(step, /#2418/, "the message names the split that has to land first");
  // Ordered before the build, so a credentialed run fails in seconds instead of after one.
  assert.ok(
    workflow.indexOf("Refuse a Developer ID build") < workflow.search(/npx tauri build/),
    "the refusal comes before the build",
  );
});

test("the step reader finds a named step and stops at the next one", () => {
  assert.equal(stepText("jobs:\n  package:\n    steps:\n      - run: echo hi\n", "Refuse a Developer ID build"), undefined);
  const workflow = "jobs:\n  package:\n    steps:\n      - name: Refuse a Developer ID build\n        run: exit 1\n      - run: echo hi\n";
  assert.equal(stepText(workflow, "Refuse a Developer ID build"), "      - name: Refuse a Developer ID build\n        run: exit 1");
});
