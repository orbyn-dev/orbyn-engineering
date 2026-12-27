import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

// These read the shipped release workflow and docs, so a guard that drifts away
// from the voice-model placeholder refusal or the gated Windows signing step fails
// on every platform, even where the release job never runs.
const root = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const read = (...parts) => readFileSync(join(root, ...parts), "utf8").replaceAll("\r\n", "\n");

/** The lines of one job in the workflow, from its indented key to the next job. */
function jobBlock(workflow, name) {
  const lines = workflow.split("\n");
  const head = lines.findIndex((line) => line === `  ${name}:`);
  assert.ok(head >= 0, `release.yml has no ${name} job`);
  const body = [];
  for (const line of lines.slice(head + 1)) {
    if (/^  [a-z0-9-]+:$/.test(line)) break;
    body.push(line);
  }
  return body.join("\n");
}

/** The lines of one step in a job block, from its name to the next step. */
function stepBlock(job, name) {
  const lines = job.split("\n");
  const head = lines.findIndex((line) => line === `      - name: ${name}`);
  assert.ok(head >= 0, `package-windows has no ${name} step`);
  const body = [];
  for (const line of lines.slice(head)) {
    if (body.length > 0 && line.startsWith("      - ")) break;
    body.push(line);
  }
  return body.join("\n");
}

const workflow = read(".github", "workflows", "release.yml");

const AZURE_VALUES = {
  AZURE_CODESIGN_ENDPOINT: "vars",
  AZURE_CODESIGN_ACCOUNT: "vars",
  AZURE_CODESIGN_PROFILE: "vars",
  AZURE_TENANT_ID: "secrets",
  AZURE_CLIENT_ID: "secrets",
  AZURE_CLIENT_SECRET: "secrets",
};

test("release bundles and the updater fixture build with the same exact Node 22", () => {
  const header = workflow.split("\njobs:")[0];
  assert.match(header, /^env:\n  ORBYN_RELEASE_NODE: "22\.\d+\.\d+"$/m);
  for (const job of ["package-macos", "package-windows", "updater-e2e"]) {
    const versions = jobBlock(workflow, job)
      .split("\n")
      .filter((line) => line.trimStart().startsWith("node-version:"))
      .map((line) => line.trim());
    assert.deepEqual(versions, ["node-version: ${{ env.ORBYN_RELEASE_NODE }}"], job);
  }
});

test("both release bundle jobs require verified voice models", () => {
  for (const job of ["package-macos", "package-windows"]) {
    const block = jobBlock(workflow, job);
    assert.match(block, /ORBYN_REQUIRE_VOICE_MODELS: "1"/, `${job} must set ORBYN_REQUIRE_VOICE_MODELS=1`);
    assert.match(block, /prepare-voice-models\.sh/, `${job} must download the pinned voice models first`);
  }
});

test("both release jobs resolve both lockfiles across all features and platforms before building", () => {
  for (const job of ["package-macos", "package-windows"]) {
    const block = jobBlock(workflow, job);
    const build = block.indexOf("      - name: Prepare the app bundle");
    assert.ok(build >= 0, `${job} must prepare the bundle`);
    const beforeBuild = block.slice(0, build).split("\n").map((line) => line.trim());
    for (const manifest of ["Cargo.toml", "desktop/src-tauri/Cargo.toml"]) {
      assert.ok(
        beforeBuild.includes(`cargo metadata --locked --all-features --format-version 1 --manifest-path ${manifest} > /dev/null`),
        `${job} must populate the full license inventory for ${manifest}`,
      );
    }
  }
});

test("Windows signing is a real gated step, not a report-only warning", () => {
  const windows = jobBlock(workflow, "package-windows");
  assert.ok(!workflow.includes("no signing step exists yet"), "the old report-only step must be gone");
  for (const name of Object.keys(AZURE_VALUES)) {
    assert.ok(
      windows.includes(`\${{ vars.${name} }}`) || windows.includes(`\${{ secrets.${name} }}`),
      `package-windows must read ${name}`,
    );
  }
  assert.match(windows, /Verify Windows signing configuration/);
  assert.match(windows, /partially configured/);
  assert.match(windows, /builder is NOT signed|installer is NOT signed/);
  assert.match(windows, /artifact-signing-cli/);
  assert.match(windows, /--version 0\.12\.0/);
  assert.match(windows, /signCommand/);
  assert.match(windows, /%1/);
  assert.match(windows, /Verify Windows signatures/);
  assert.match(windows, /\$env:SIGNTOOL_PATH verify \/pa \/all/);
});

test("Windows signing stays gated on complete configuration and on the Windows job", () => {
  const windows = jobBlock(workflow, "package-windows");
  const mac = jobBlock(workflow, "package-macos");
  assert.ok(!mac.includes("artifact-signing-cli"), "macOS packaging never invokes the Windows signer");
  assert.match(windows, /if: vars\.AZURE_CODESIGN_ENDPOINT != ''/);
  assert.match(windows, /if \[ "\$present" -eq 0 \]; then/);
  for (const name of [
    "Install the Windows signing tool",
    "Locate signtool and Azure CLI for Azure Artifact Signing",
    "Verify Windows signatures",
  ]) {
    assert.match(stepBlock(windows, name), /if: vars\.AZURE_CODESIGN_ENDPOINT != ''/, `${name} must run only when signing is configured`);
    assert.ok(!stepBlock(windows, name).includes("secrets.AZURE"), `${name} must not receive Azure secrets`);
  }
});

test("Azure signing values are step-scoped and the signer gets the located tool paths", () => {
  const windows = jobBlock(workflow, "package-windows");
  const [jobEnv] = windows.split("    steps:");
  assert.ok(!jobEnv.includes("AZURE_"), "none of the Azure values may be job-level environment");
  for (const [name, kind] of Object.entries(AZURE_VALUES)) {
    const reference = `\${{ ${kind}.${name} }}`;
    for (const step of ["Verify Windows signing configuration", "Build the Windows bundles"]) {
      assert.ok(stepBlock(windows, step).includes(reference), `${step} must receive ${name}`);
    }
  }
  const locate = stepBlock(windows, "Locate signtool and Azure CLI for Azure Artifact Signing");
  assert.match(locate, /SIGNTOOL_PATH=\$\(\$signtool\.FullName\)/);
  assert.match(locate, /AZURE_CLI_PATH=\$azureCli/);
  assert.match(locate, /GITHUB_ENV/);
  assert.match(locate, /az\.cmd/);
  assert.match(locate, /arm64/);
  const build = stepBlock(windows, "Build the Windows bundles");
  assert.match(build, /artifact-signing-cli/);
});

test("the docs name the provisioning values and track the missing credentials", () => {
  const docs = read("docs", "releasing.md");
  for (const name of [
    ...Object.keys(AZURE_VALUES),
    "SIGNTOOL_PATH",
    "AZURE_CLI_PATH",
    "#3810",
    "ORBYN_REQUIRE_VOICE_MODELS=1",
  ]) {
    assert.ok(docs.includes(name), `releasing.md must mention ${name}`);
  }
});
