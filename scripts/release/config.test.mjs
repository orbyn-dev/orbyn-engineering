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

const workflow = read(".github", "workflows", "release.yml");

test("both release bundle jobs require verified voice models", () => {
  for (const job of ["package-macos", "package-windows"]) {
    const block = jobBlock(workflow, job);
    assert.match(block, /ORBYN_REQUIRE_VOICE_MODELS: "1"/, `${job} must set ORBYN_REQUIRE_VOICE_MODELS=1`);
    assert.match(block, /prepare-voice-models\.sh/, `${job} must download the pinned voice models first`);
  }
});

test("Windows signing is a real gated step, not a report-only warning", () => {
  const windows = jobBlock(workflow, "package-windows");
  assert.ok(!workflow.includes("no signing step exists yet"), "the old report-only step must be gone");
  for (const name of [
    "AZURE_CODESIGN_ENDPOINT",
    "AZURE_CODESIGN_ACCOUNT",
    "AZURE_CODESIGN_PROFILE",
    "AZURE_TENANT_ID",
    "AZURE_CLIENT_ID",
    "AZURE_CLIENT_SECRET",
  ]) {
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
  assert.match(windows, /signtool verify \/pa \/all/);
});

test("Windows signing stays gated on complete configuration and on the Windows job", () => {
  const windows = jobBlock(workflow, "package-windows");
  const mac = jobBlock(workflow, "package-macos");
  assert.ok(!mac.includes("artifact-signing-cli"), "macOS packaging never invokes the Windows signer");
  assert.match(windows, /if: env\.AZURE_CODESIGN_ENDPOINT != ''/);
  assert.match(windows, /if \[ "\$present" -eq 0 \]; then/);
});

test("the docs name the provisioning values and track the missing credentials", () => {
  const docs = read("docs", "releasing.md");
  for (const name of [
    "AZURE_CODESIGN_ENDPOINT",
    "AZURE_CODESIGN_ACCOUNT",
    "AZURE_CODESIGN_PROFILE",
    "AZURE_TENANT_ID",
    "AZURE_CLIENT_ID",
    "AZURE_CLIENT_SECRET",
    "#3810",
    "ORBYN_REQUIRE_VOICE_MODELS=1",
  ]) {
    assert.ok(docs.includes(name), `releasing.md must mention ${name}`);
  }
});
