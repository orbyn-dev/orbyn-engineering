// Builds and signs local macOS bundles (`Orbyn Engineering.app` and `Orbyn Computer Use.app`)
// using `ORBYN_MACOS_SIGNING_IDENTITY` (defaults to ad-hoc `"-"` when unset).
import { execFileSync } from "node:child_process";
import { existsSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { resolveMacOsSigningIdentity, validateMacOsSigningIdentity } from "./signing-identity.mjs";

const CONTROL_CHARS_RE = /[\u0000-\u001f\u007f]/;
export const MAIN_APP_NAME = "Orbyn Engineering.app";
export const HELPER_APP_NAME = "Orbyn Computer Use.app";

function resolveSafeEnvValue(raw, label, fallback = "") {
  if (raw === undefined) return fallback;
  if (typeof raw !== "string" || CONTROL_CHARS_RE.test(raw)) {
    throw new Error(`${label} contains invalid control characters`);
  }
  const trimmed = raw.trim();
  if (!trimmed) return fallback;
  if (trimmed.startsWith("-")) throw new Error(`${label} cannot start with "-" (got "${trimmed}")`);
  return trimmed;
}

function parseBundles(raw) {
  if (typeof raw !== "string" || CONTROL_CHARS_RE.test(raw)) {
    throw new Error("--bundles must be a non-empty comma-separated bundle list");
  }
  const bundleTypes = raw.split(",").map((part) => part.trim());
  if (!bundleTypes.length || bundleTypes.some((token) => !token || token.startsWith("-"))) {
    throw new Error(`--bundles contains an empty or flag-like token: "${raw}"`);
  }
  return { bundles: bundleTypes.join(","), bundleTypes };
}

export function parseArgs(argv = []) {
  const options = { bundles: "app", skipPrepare: false, dryRun: false, help: false };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--bundles") {
      if (i + 1 >= argv.length) throw new Error("--bundles requires a value");
      options.bundles = parseBundles(argv[++i]).bundles;
    } else if (arg === "--skip-prepare") options.skipPrepare = true;
    else if (arg === "--dry-run") options.dryRun = true;
    else if (arg === "-h" || arg === "--help") options.help = true;
    else throw new Error(`Unknown argument: ${arg}`);
  }
  return options;
}

/** Builds the `--config` JSON override passed to `tauri build`. */
export function buildTauriSigningConfig({ env = process.env, signingIdentity } = {}) {
  const resolved = signingIdentity !== undefined
    ? validateMacOsSigningIdentity(signingIdentity, "signingIdentity")
    : resolveMacOsSigningIdentity(env);
  const hardenedRuntime = !resolved.isAdHoc && env?.ORBYN_MACOS_HARDENED_RUNTIME === "1";
  return { bundle: { macOS: { signingIdentity: resolved.identity, hardenedRuntime } } };
}

/** Computes the commands, Tauri config override, and verification targets for a local macOS build. */
export function buildLocalAppPlan({ root, env = process.env, bundles = "app", skipPrepare = false, signingIdentity } = {}) {
  if (!root) throw new Error("buildLocalAppPlan requires a repository root path");
  const { bundles: normalizedBundles, bundleTypes } = parseBundles(bundles);
  const resolved = signingIdentity !== undefined
    ? validateMacOsSigningIdentity(signingIdentity, "signingIdentity")
    : resolveMacOsSigningIdentity(env);
  const target = resolveSafeEnvValue(env?.ORBYN_TARGET, "ORBYN_TARGET", "");
  const profile = resolveSafeEnvValue(env?.ORBYN_CARGO_PROFILE, "ORBYN_CARGO_PROFILE", "release");
  const isDebug = profile === "dev" || profile === "debug";
  const profileDir = isDebug ? "debug" : profile;
  const tauriConfig = buildTauriSigningConfig({ env, signingIdentity: resolved.identity });
  const tauriConfigJson = JSON.stringify(tauriConfig);
  const desktopDir = join(root, "desktop");
  const tauriDir = join(desktopDir, "src-tauri");
  const targetBase = env?.CARGO_TARGET_DIR ? resolve(tauriDir, env.CARGO_TARGET_DIR) : join(tauriDir, "target");
  const targetSegments = target ? [target, profileDir] : [profileDir];
  const mainAppPath = join(targetBase, ...targetSegments, "bundle", "macos", MAIN_APP_NAME);
  const helperAppPath = join(mainAppPath, "Contents", "Resources", "helpers", HELPER_APP_NAME);
  const stagedHelperAppPath = join(root, "build", "helpers", HELPER_APP_NAME);
  const commands = [
    ...(!skipPrepare ? [{ label: "prepare-bundle", command: "npm", args: ["run", "prepare-bundle"], cwd: desktopDir }] : []),
    {
      label: "tauri-build",
      command: "npx",
      args: [
        "tauri", "build", "--bundles", normalizedBundles,
        ...(target ? ["--target", target] : []),
        "--config", tauriConfigJson,
        ...(isDebug ? ["--debug"] : profile !== "release" ? ["--", "--profile", profile] : []),
      ],
      cwd: desktopDir,
    },
  ];
  const buildsApp = bundleTypes.some((t) => t === "app" || t === "dmg" || t === "all");
  const verifyPaths = buildsApp ? [mainAppPath, helperAppPath] : skipPrepare ? [] : [stagedHelperAppPath];
  return {
    identity: resolved.identity,
    isAdHoc: resolved.isAdHoc,
    hardenedRuntime: tauriConfig.bundle.macOS.hardenedRuntime,
    bundles: normalizedBundles,
    target,
    profile,
    skipPrepare,
    desktopDir,
    tauriConfig,
    tauriConfigJson,
    commands,
    mainAppPath,
    helperAppPath,
    stagedHelperAppPath,
    verifyPaths,
  };
}

export function runLocalAppBuild({
  root, env = process.env, argv = [], platform = process.platform,
  execFile = execFileSync, fileExists = existsSync, log = console.log,
} = {}) {
  const options = parseArgs(argv);
  if (options.help) {
    log("Usage: node scripts/macos/build-local-app.mjs [--bundles <list>] [--skip-prepare] [--dry-run]");
    return { help: true, dryRun: false, plan: null };
  }
  const plan = buildLocalAppPlan({ root, env, bundles: options.bundles, skipPrepare: options.skipPrepare });
  if (options.dryRun) {
    log(`Signing identity: ${plan.identity} (${plan.isAdHoc ? "ad-hoc" : "local certificate"})`);
    log(`Tauri config: ${plan.tauriConfigJson}`);
    for (const step of plan.commands) log(`[dry-run] (${step.cwd}) ${step.command} ${step.args.join(" ")}`);
    for (const targetPath of plan.verifyPaths) log(`[dry-run] codesign --verify --deep --strict -- ${targetPath}`);
    return { help: false, dryRun: true, plan };
  }
  if (platform !== "darwin") throw new Error(`build-local-app requires macOS (darwin), got ${platform}`);
  const childEnv = { ...env, ORBYN_MACOS_SIGNING_IDENTITY: plan.identity };
  // Clear ambient APPLE_SIGNING_IDENTITY so Tauri honors --config bundle.macOS.signingIdentity.
  delete childEnv.APPLE_SIGNING_IDENTITY;
  for (const step of plan.commands) {
    execFile(step.command, step.args, { cwd: step.cwd, stdio: "inherit", env: childEnv });
  }
  for (const targetPath of plan.verifyPaths) {
    if (!fileExists(targetPath)) throw new Error(`Expected signed macOS bundle not found at ${targetPath}`);
    execFile("codesign", ["--verify", "--deep", "--strict", "--", targetPath], { stdio: "inherit" });
  }
  return { help: false, dryRun: false, plan };
}

const isMain = process.argv[1] && resolve(process.argv[1]) === resolve(fileURLToPath(import.meta.url));
if (isMain) {
  try {
    runLocalAppBuild({ root: resolve(dirname(fileURLToPath(import.meta.url)), "..", ".."), argv: process.argv.slice(2) });
  } catch (error) {
    console.error(`build-local-app: ${error instanceof Error ? error.message : String(error)}`);
    process.exit(1);
  }
}
