import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";
import {
  buildLocalAppPlan, buildTauriSigningConfig, HELPER_APP_NAME, MAIN_APP_NAME, parseArgs, runLocalAppBuild,
} from "./build-local-app.mjs";
import { resolveMacOsSigningIdentity, validateMacOsSigningIdentity } from "./signing-identity.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const scriptPath = join(root, "scripts", "macos", "build-local-app.mjs");

test("resolveMacOsSigningIdentity defaults to '-', trims names, and rejects invalid/dash values", () => {
  assert.deepEqual(resolveMacOsSigningIdentity({}), { identity: "-", isAdHoc: true });
  assert.deepEqual(resolveMacOsSigningIdentity({ ORBYN_MACOS_SIGNING_IDENTITY: "-" }), { identity: "-", isAdHoc: true });
  assert.deepEqual(resolveMacOsSigningIdentity({ ORBYN_MACOS_SIGNING_IDENTITY: "  Orbyn Local Dev  " }), {
    identity: "Orbyn Local Dev",
    isAdHoc: false,
  });
  for (const bad of ["", "   ", " \t ", "Orbyn\0Dev", "Orbyn\rDev", "Orbyn\nDev", "\x1b", "-bad", "--no-sign", 123]) {
    assert.throws(() => resolveMacOsSigningIdentity({ ORBYN_MACOS_SIGNING_IDENTITY: bad }), /ORBYN_MACOS_SIGNING_IDENTITY/);
    assert.throws(() => validateMacOsSigningIdentity(bad, "--signing-identity"), /--signing-identity/);
  }
});

test("buildTauriSigningConfig sets signingIdentity and keeps hardenedRuntime false unless opted in", () => {
  assert.deepEqual(buildTauriSigningConfig({ env: {} }), { bundle: { macOS: { signingIdentity: "-", hardenedRuntime: false } } });
  assert.deepEqual(buildTauriSigningConfig({ env: { ORBYN_MACOS_HARDENED_RUNTIME: "1" } }), {
    bundle: { macOS: { signingIdentity: "-", hardenedRuntime: false } },
  });
  assert.deepEqual(buildTauriSigningConfig({ env: { ORBYN_MACOS_SIGNING_IDENTITY: "Orbyn Local Dev" } }), {
    bundle: { macOS: { signingIdentity: "Orbyn Local Dev", hardenedRuntime: false } },
  });
  assert.deepEqual(
    buildTauriSigningConfig({ env: { ORBYN_MACOS_SIGNING_IDENTITY: "Orbyn Local Dev", ORBYN_MACOS_HARDENED_RUNTIME: "1" } }),
    { bundle: { macOS: { signingIdentity: "Orbyn Local Dev", hardenedRuntime: true } } },
  );
});

test("parseArgs supports flags and rejects empty, malformed, or flag-like --bundles tokens", () => {
  assert.deepEqual(parseArgs([]), { bundles: "app", skipPrepare: false, dryRun: false, help: false });
  assert.deepEqual(parseArgs(["--bundles", "app, dmg", "--skip-prepare", "--dry-run"]), {
    bundles: "app,dmg", skipPrepare: true, dryRun: true, help: false,
  });
  assert.deepEqual(parseArgs(["--help"]), { bundles: "app", skipPrepare: false, dryRun: false, help: true });
  for (const args of [["--bundles"], ["--bundles", "  "], ["--bundles", ",,,"], ["--bundles", "app,"], ["--bundles", "--dry-run"], ["--bundles", "app\ndmg"], ["--unknown"]]) {
    assert.throws(() => parseArgs(args));
  }
});

test("buildLocalAppPlan honors ORBYN_TARGET, ORBYN_CARGO_PROFILE, CARGO_TARGET_DIR, and bundle verify rules", () => {
  const repoRoot = resolve(tmpdir(), "orbyn-repo");
  const ciPlan = buildLocalAppPlan({
    root: repoRoot,
    env: {
      ORBYN_MACOS_SIGNING_IDENTITY: "Orbyn Local Dev",
      ORBYN_TARGET: "aarch64-apple-darwin",
      ORBYN_CARGO_PROFILE: "ci-release",
      CARGO_TARGET_DIR: "../custom-target",
    },
    bundles: "dmg",
    skipPrepare: true,
  });
  assert.equal(ciPlan.commands.length, 1);
  assert.deepEqual(ciPlan.commands[0].args, [
    "tauri", "build", "--bundles", "dmg", "--target", "aarch64-apple-darwin",
    "--config", JSON.stringify({ bundle: { macOS: { signingIdentity: "Orbyn Local Dev", hardenedRuntime: false } } }),
    "--", "--profile", "ci-release",
  ]);
  const expectedApp = join(repoRoot, "desktop", "custom-target", "aarch64-apple-darwin", "ci-release", "bundle", "macos", MAIN_APP_NAME);
  assert.deepEqual(ciPlan.verifyPaths, [expectedApp, join(expectedApp, "Contents", "Resources", "helpers", HELPER_APP_NAME)]);

  const devPlan = buildLocalAppPlan({ root: repoRoot, env: { ORBYN_CARGO_PROFILE: "dev" }, bundles: "all" });
  assert.equal(devPlan.commands[1].args.at(-1), "--debug");
  assert.equal(devPlan.verifyPaths.length, 2);
  assert.ok(devPlan.mainAppPath.includes(join("desktop", "src-tauri", "target", "debug", "bundle", "macos")));

  for (const badEnv of [{ ORBYN_TARGET: "-bad" }, { ORBYN_TARGET: "a\nb" }, { ORBYN_CARGO_PROFILE: "-release" }]) {
    assert.throws(() => buildLocalAppPlan({ root: repoRoot, env: badEnv }));
  }
});

test("runLocalAppBuild --dry-run exits 0 without spawning cargo/tauri and rejects invalid env", () => {
  const calls = [];
  const dry = runLocalAppBuild({
    root: "/tmp/orbyn-repo", env: { ORBYN_MACOS_SIGNING_IDENTITY: "Orbyn Local Dev" }, argv: ["--dry-run"],
    platform: "linux", execFile: (...args) => calls.push(args), log: () => {},
  });
  assert.equal(dry.dryRun, true);
  assert.deepEqual(calls, []);

  const okCli = spawnSync(process.execPath, [scriptPath, "--dry-run"], {
    encoding: "utf8", env: { ...process.env, ORBYN_MACOS_SIGNING_IDENTITY: "Orbyn Local Dev" },
  });
  assert.equal(okCli.status, 0, okCli.stderr);
  assert.match(okCli.stdout, /"signingIdentity":"Orbyn Local Dev"/);

  const badCli = spawnSync(process.execPath, [scriptPath, "--dry-run"], {
    encoding: "utf8", env: { ...process.env, ORBYN_MACOS_SIGNING_IDENTITY: "   " },
  });
  assert.notEqual(badCli.status, 0);
  assert.match(badCli.stderr, /ORBYN_MACOS_SIGNING_IDENTITY/);
});

test("runLocalAppBuild verifies real bundles on darwin, fails when missing, and rejects non-darwin", () => {
  assert.throws(() => runLocalAppBuild({ root: "/tmp/orbyn-repo", env: {}, argv: [], platform: "linux", execFile: () => {} }), /requires macOS/);
  const tempRoot = mkdtempSync(join(tmpdir(), "orbyn-local-build-"));
  try {
    const calls = [];
    const result = runLocalAppBuild({
      root: tempRoot, env: { ORBYN_MACOS_SIGNING_IDENTITY: "Orbyn Local Dev", APPLE_SIGNING_IDENTITY: "Ignored" },
      argv: [], platform: "darwin",
      execFile: (command, args, opts) => {
        calls.push({ command, args, opts });
        if (command === "npx") {
          mkdirSync(join(tempRoot, "desktop/src-tauri/target/release/bundle/macos", MAIN_APP_NAME, "Contents/Resources/helpers", HELPER_APP_NAME), { recursive: true });
        }
      },
    });
    assert.equal(calls.length, 4);
    assert.equal(calls[0].opts.env.APPLE_SIGNING_IDENTITY, undefined);
    assert.equal(calls[0].opts.env.ORBYN_MACOS_SIGNING_IDENTITY, "Orbyn Local Dev");
    assert.deepEqual(calls[2].args, ["--verify", "--deep", "--strict", "--", result.plan.mainAppPath]);
    assert.deepEqual(calls[3].args, ["--verify", "--deep", "--strict", "--", result.plan.helperAppPath]);
    assert.throws(() => runLocalAppBuild({ root: join(tempRoot, "missing"), env: {}, argv: [], platform: "darwin", execFile: () => {} }), /Expected signed macOS bundle not found/);
  } finally {
    rmSync(tempRoot, { recursive: true, force: true });
  }
});

test("desktop/package.json wires build:macos and prepare-bundle forwards env", () => {
  const pkg = JSON.parse(readFileSync(join(root, "desktop", "package.json"), "utf8"));
  assert.equal(pkg.scripts["build:macos"], "node ../scripts/macos/build-local-app.mjs");
  assert.match(readFileSync(join(root, "scripts", "prepare-bundle.mjs"), "utf8"), /stageComputerUseHelper\([^)]*env:\s*process\.env/);
});
