// Builds and stages the macOS Computer Use helper `.app` bundle into `build/helpers/Orbyn Computer Use.app`.
// On non-macOS targets (Windows/Linux), writes `build/helpers/README.txt` so Tauri's
// `../../build/helpers` resource entry always resolves in CI and cross-platform builds.
import { execFileSync } from "node:child_process";
import { chmodSync, cpSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { resolveMacOsSigningIdentity, validateMacOsSigningIdentity } from "./signing-identity.mjs";

export const HELPER_APP_NAME = "Orbyn Computer Use.app";
export const HELPER_BUNDLE_ID = "com.kinqsradio.orbyn.computer-use";
export const HELPER_DISPLAY_NAME = "Orbyn Computer Use";
export const HELPER_EXECUTABLE = "orbyn-computer-use";
export const HELPER_PACKAGE = "orbyn-computer-helper";
export const HELPER_ICON_FILE = "OrbynComputerUse.icns";
export const HELPER_MIN_MACOS = "13.0";
export const HELPER_PKG_INFO = "APPL????";
export const PLACEHOLDER_TEXT =
  "No macOS Computer Use helper app in this build (non-macOS target).\n";

export const USAGE_DESCRIPTIONS = Object.freeze({
  NSAccessibilityUsageDescription:
    "Orbyn Computer Use inspects UI elements and performs consented desktop actions on your behalf.",
  NSScreenCaptureUsageDescription:
    "Orbyn Computer Use captures window images so Orbyn can see the apps you ask it to help with.",
  NSAppleEventsUsageDescription:
    "Orbyn Computer Use communicates with macOS apps so Orbyn can perform consented actions on your behalf.",
  NSMicrophoneUsageDescription:
    "Orbyn Computer Use checks microphone status for hands-free voice and desktop workflows.",
});

export function isMacOsTarget(target) {
  return typeof target === "string" && target.includes("darwin");
}

function escapeXml(value) {
  return String(value)
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&apos;");
}

/**
 * Generates the XML `Contents/Info.plist` for `Orbyn Computer Use.app`.
 */
export function renderHelperInfoPlist({
  version,
  buildVersion = version,
  minimumSystemVersion = HELPER_MIN_MACOS,
} = {}) {
  if (typeof version !== "string" || !version.trim()) {
    throw new Error("renderHelperInfoPlist requires a non-empty version string.");
  }
  const cleanVersion = version.trim();
  const cleanBuildVersion =
    typeof buildVersion === "string" && buildVersion.trim() ? buildVersion.trim() : cleanVersion;

  return `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key>
  <string>${escapeXml(HELPER_BUNDLE_ID)}</string>
  <key>CFBundleName</key>
  <string>${escapeXml(HELPER_DISPLAY_NAME)}</string>
  <key>CFBundleDisplayName</key>
  <string>${escapeXml(HELPER_DISPLAY_NAME)}</string>
  <key>CFBundleExecutable</key>
  <string>${escapeXml(HELPER_EXECUTABLE)}</string>
  <key>CFBundleIconFile</key>
  <string>${escapeXml(HELPER_ICON_FILE)}</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${escapeXml(cleanVersion)}</string>
  <key>CFBundleVersion</key>
  <string>${escapeXml(cleanBuildVersion)}</string>
  <key>LSMinimumSystemVersion</key>
  <string>${escapeXml(minimumSystemVersion)}</string>
  <key>LSUIElement</key>
  <true/>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSAccessibilityUsageDescription</key>
  <string>${escapeXml(USAGE_DESCRIPTIONS.NSAccessibilityUsageDescription)}</string>
  <key>NSScreenCaptureUsageDescription</key>
  <string>${escapeXml(USAGE_DESCRIPTIONS.NSScreenCaptureUsageDescription)}</string>
  <key>NSAppleEventsUsageDescription</key>
  <string>${escapeXml(USAGE_DESCRIPTIONS.NSAppleEventsUsageDescription)}</string>
  <key>NSMicrophoneUsageDescription</key>
  <string>${escapeXml(USAGE_DESCRIPTIONS.NSMicrophoneUsageDescription)}</string>
</dict>
</plist>
`;
}

export function readTauriVersion(root) {
  const confPath = join(root, "desktop", "src-tauri", "tauri.conf.json");
  const conf = JSON.parse(readFileSync(confPath, "utf8"));
  if (typeof conf.version !== "string" || !conf.version.trim()) {
    throw new Error(`Missing or invalid version in ${confPath}`);
  }
  return conf.version.trim();
}

export function resolveHelperIconPath(root) {
  const dedicated = join(root, "desktop", "src-tauri", "icons", HELPER_ICON_FILE);
  if (existsSync(dedicated)) return dedicated;
  const fallback = join(root, "desktop", "src-tauri", "icons", "icon.icns");
  if (existsSync(fallback)) return fallback;
  throw new Error(`Missing macOS app icon at ${dedicated} or ${fallback}`);
}

function resolveHelperSigningIdentity({ signAdHoc, signingIdentity, env }) {
  if (signAdHoc === false || signingIdentity === null) {
    return null;
  }
  if (signingIdentity !== undefined) {
    return validateMacOsSigningIdentity(signingIdentity, "signingIdentity").identity;
  }
  if (signAdHoc === true) {
    return resolveMacOsSigningIdentity(env).identity;
  }
  return null;
}

/**
 * Assembles `<helpersDir>/Orbyn Computer Use.app` from an already-built executable binary.
 */
export function assembleHelperAppBundle({
  binaryPath,
  helpersDir,
  version,
  iconPath,
  signAdHoc,
  signingIdentity,
  env = process.env,
  execFile = execFileSync,
}) {
  if (!existsSync(binaryPath)) {
    throw new Error(`Missing helper executable at ${binaryPath}`);
  }
  if (!existsSync(iconPath)) {
    throw new Error(`Missing helper icon at ${iconPath}`);
  }
  const resolvedIdentity = resolveHelperSigningIdentity({ signAdHoc, signingIdentity, env });

  rmSync(helpersDir, { recursive: true, force: true });
  const appPath = join(helpersDir, HELPER_APP_NAME);
  const contentsDir = join(appPath, "Contents");
  const macOsDir = join(contentsDir, "MacOS");
  const resourcesDir = join(contentsDir, "Resources");

  mkdirSync(macOsDir, { recursive: true });
  mkdirSync(resourcesDir, { recursive: true });

  const executablePath = join(macOsDir, HELPER_EXECUTABLE);
  cpSync(binaryPath, executablePath);
  chmodSync(executablePath, 0o755);

  const pkgInfoPath = join(contentsDir, "PkgInfo");
  writeFileSync(pkgInfoPath, HELPER_PKG_INFO);

  const destIconPath = join(resourcesDir, HELPER_ICON_FILE);
  cpSync(iconPath, destIconPath);

  const infoPlistPath = join(contentsDir, "Info.plist");
  writeFileSync(infoPlistPath, renderHelperInfoPlist({ version }));

  if (resolvedIdentity !== null) {
    execFile("codesign", ["--force", "--sign", resolvedIdentity, "--deep", "--", appPath], {
      stdio: "inherit",
    });
    execFile("codesign", ["--verify", "--deep", "--strict", "--", appPath], { stdio: "inherit" });
  }

  return {
    staged: true,
    appPath,
    executablePath,
    pkgInfoPath,
    iconPath: destIconPath,
    infoPlistPath,
    version,
    signingIdentity: resolvedIdentity,
  };
}

/**
 * Builds and stages `build/helpers/Orbyn Computer Use.app` on macOS targets, or writes a
 * `build/helpers/README.txt` placeholder on non-macOS targets.
 */
export function stageComputerUseHelper({
  root,
  buildDir = join(root, "build"),
  target,
  profile = "release",
  flags = {},
  env = process.env,
  platform = process.platform,
  binaryPath: prebuiltBinaryPath = null,
  signAdHoc = platform === "darwin",
  signingIdentity,
  execFile = execFileSync,
}) {
  const helpersDir = join(buildDir, "helpers");

  if (!isMacOsTarget(target)) {
    rmSync(helpersDir, { recursive: true, force: true });
    mkdirSync(helpersDir, { recursive: true });
    const readmePath = join(helpersDir, "README.txt");
    writeFileSync(readmePath, PLACEHOLDER_TEXT);
    return {
      staged: false,
      reason: "non-macos-target",
      target,
      destDir: helpersDir,
      readmePath,
    };
  }

  const resolvedIdentity = resolveHelperSigningIdentity({ signAdHoc, signingIdentity, env });

  let binaryPath = prebuiltBinaryPath;
  if (!binaryPath) {
    const mergedEnv = { ...env, ...flags };
    execFile(
      "cargo",
      [
        "build",
        "--profile",
        profile,
        "-p",
        HELPER_PACKAGE,
        "--bin",
        HELPER_EXECUTABLE,
        "--target",
        target,
      ],
      { cwd: root, stdio: "inherit", env: mergedEnv },
    );
    const cargoTargetDir = mergedEnv.CARGO_TARGET_DIR
      ? resolve(root, mergedEnv.CARGO_TARGET_DIR)
      : join(root, "target");
    const profileDir = profile === "dev" ? "debug" : profile;
    binaryPath = join(cargoTargetDir, target, profileDir, HELPER_EXECUTABLE);
  }

  const version = readTauriVersion(root);
  const iconPath = resolveHelperIconPath(root);
  return {
    ...assembleHelperAppBundle({
      binaryPath,
      helpersDir,
      version,
      iconPath,
      signAdHoc: resolvedIdentity !== null,
      signingIdentity: resolvedIdentity,
      env,
      execFile,
    }),
    target,
    destDir: helpersDir,
  };
}

export function parseCliArgs(argv) {
  const options = {};
  const requireValue = (flag, index) => {
    if (index + 1 >= argv.length || !argv[index + 1]) {
      throw new Error(`${flag} requires a value`);
    }
    return argv[index + 1];
  };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--target") {
      options.target = requireValue(arg, i);
      i += 1;
    } else if (arg === "--profile") {
      options.profile = requireValue(arg, i);
      i += 1;
    } else if (arg === "--build-dir") {
      options.buildDir = resolve(requireValue(arg, i));
      i += 1;
    } else if (arg === "--binary") {
      options.binaryPath = resolve(requireValue(arg, i));
      i += 1;
    } else if (arg === "--signing-identity") {
      options.signingIdentity = validateMacOsSigningIdentity(
        requireValue(arg, i),
        "--signing-identity",
      ).identity;
      i += 1;
    } else if (arg === "--no-sign") {
      options.signAdHoc = false;
    } else if (arg === "-h" || arg === "--help") {
      options.help = true;
    } else {
      throw new Error(`Unknown argument: ${arg}`);
    }
  }
  return options;
}

const isMain =
  process.argv[1] && resolve(process.argv[1]) === resolve(fileURLToPath(import.meta.url));

if (isMain) {
  const options = parseCliArgs(process.argv.slice(2));
  if (options.help) {
    console.log(
      "Usage: node scripts/macos/build-computer-use-helper.mjs [--target <triple>] [--profile <profile>] [--build-dir <dir>] [--binary <path>] [--signing-identity <id>] [--no-sign]",
    );
    process.exit(0);
  }
  const root = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
  const target =
    options.target ??
    process.env.ORBYN_TARGET ??
    /host: (\S+)/.exec(execFileSync("rustc", ["-vV"], { encoding: "utf8" }))[1];
  const profile = options.profile ?? (process.env.ORBYN_CARGO_PROFILE || "release");
  const result = stageComputerUseHelper({
    root,
    buildDir: options.buildDir ?? join(root, "build"),
    target,
    profile,
    env: process.env,
    binaryPath: options.binaryPath ?? null,
    signAdHoc: options.signAdHoc ?? process.platform === "darwin",
    signingIdentity: options.signingIdentity,
  });
  if (result.staged) {
    console.log(`Staged helper app (${result.version}): ${result.appPath}`);
  } else {
    console.log(`Staged non-macOS helper placeholder: ${result.readmePath}`);
  }
}
