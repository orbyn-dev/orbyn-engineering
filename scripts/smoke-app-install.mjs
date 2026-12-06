import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { executableName } from "./updater-e2e-lib.mjs";

const WINDOWS_NON_APP_EXES = /^(uninstall|orbynd?|orbyn-engine-host)\.exe$/i;

/** Resolves the main executable inside a packaged macOS `.app` bundle via `Info.plist`. */
export function resolveMacosAppExecutable(appDir) {
  const plistPath = join(appDir, "Contents", "Info.plist");
  if (!existsSync(plistPath)) {
    throw new Error(`Missing Info.plist in app bundle: ${plistPath}`);
  }
  const name = executableName(readFileSync(plistPath, "utf8"));
  if (!name) {
    throw new Error(`Missing CFBundleExecutable in ${plistPath}`);
  }
  const exePath = join(appDir, "Contents", "MacOS", name);
  if (!existsSync(exePath)) {
    throw new Error(`Missing app executable ${exePath} declared by CFBundleExecutable in ${plistPath}`);
  }
  return exePath;
}

/** Resolves the single packaged app executable from a Windows install directory. */
export function resolveWindowsAppExecutable(installedDir) {
  const apps = existsSync(installedDir)
    ? readdirSync(installedDir)
        .filter((name) => /\.exe$/i.test(name) && !WINDOWS_NON_APP_EXES.test(name))
        .map((name) => join(installedDir, name))
    : [];
  if (apps.length !== 1) {
    throw new Error(`Expected one app, found: ${apps.join(", ") || "(none)"}`);
  }
  return apps[0];
}
