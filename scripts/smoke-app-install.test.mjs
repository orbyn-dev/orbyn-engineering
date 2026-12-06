import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { resolveMacosAppExecutable, resolveWindowsAppExecutable } from "./smoke-app-install.mjs";

function makeTempDir(t) {
  const dir = mkdtempSync(join(tmpdir(), "orbyn-smoke-install-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return dir;
}

function writeMacosBundle(root, { executable = "orbyn-engineering", binaries = [], includePlist = true, includeExecutableKey = true } = {}) {
  const appDir = join(root, "Orbyn Engineering.app");
  const contentsDir = join(appDir, "Contents");
  const macosDir = join(contentsDir, "MacOS");
  mkdirSync(macosDir, { recursive: true });
  for (const bin of binaries) {
    writeFileSync(join(macosDir, bin), "");
  }
  if (includePlist) {
    const exeEntry = includeExecutableKey
      ? `  <key>CFBundleExecutable</key>\n  <string>${executable}</string>\n`
      : "";
    writeFileSync(
      join(contentsDir, "Info.plist"),
      `<?xml version="1.0" encoding="UTF-8"?>\n<plist version="1.0">\n<dict>\n  <key>CFBundleName</key>\n  <string>Orbyn Engineering</string>\n${exeEntry}</dict>\n</plist>\n`,
    );
  }
  return appDir;
}

test("resolveMacosAppExecutable picks CFBundleExecutable instead of alphabetical helper binary", (t) => {
  const dir = makeTempDir(t);
  const appDir = writeMacosBundle(dir, {
    executable: "orbyn-engineering",
    binaries: ["orbyn", "orbyn-engine-host", "orbyn-engineering", "orbynd"],
  });
  assert.equal(resolveMacosAppExecutable(appDir), join(appDir, "Contents", "MacOS", "orbyn-engineering"));
});

test("resolveMacosAppExecutable throws when Info.plist is missing", (t) => {
  const dir = makeTempDir(t);
  const appDir = writeMacosBundle(dir, {
    binaries: ["orbyn-engineering"],
    includePlist: false,
  });
  assert.throws(() => resolveMacosAppExecutable(appDir), /Info\.plist/);
});

test("resolveMacosAppExecutable throws when CFBundleExecutable is missing", (t) => {
  const dir = makeTempDir(t);
  const appDir = writeMacosBundle(dir, {
    binaries: ["orbyn-engineering"],
    includeExecutableKey: false,
  });
  assert.throws(() => resolveMacosAppExecutable(appDir), /CFBundleExecutable/);
});

test("resolveMacosAppExecutable throws when declared executable binary is missing", (t) => {
  const dir = makeTempDir(t);
  const appDir = writeMacosBundle(dir, {
    executable: "orbyn-engineering",
    binaries: ["orbyn", "orbyn-engine-host", "orbynd"],
  });
  assert.throws(() => resolveMacosAppExecutable(appDir), /orbyn-engineering/);
});

test("resolveWindowsAppExecutable excludes helper and uninstaller executables", (t) => {
  const dir = makeTempDir(t);
  for (const name of ["orbyn.exe", "orbynd.exe", "orbyn-engine-host.exe", "orbyn-engineering.exe", "uninstall.exe"]) {
    writeFileSync(join(dir, name), "");
  }
  assert.equal(resolveWindowsAppExecutable(dir), join(dir, "orbyn-engineering.exe"));
});

test("resolveWindowsAppExecutable throws when zero or multiple app executables remain", (t) => {
  const emptyDir = makeTempDir(t);
  for (const name of ["orbyn.exe", "orbynd.exe", "orbyn-engine-host.exe", "uninstall.exe"]) {
    writeFileSync(join(emptyDir, name), "");
  }
  assert.throws(() => resolveWindowsAppExecutable(emptyDir), /Expected one app/);

  const multiDir = makeTempDir(t);
  for (const name of ["orbyn-engineering.exe", "other-app.exe"]) {
    writeFileSync(join(multiDir, name), "");
  }
  assert.throws(() => resolveWindowsAppExecutable(multiDir), /Expected one app/);
});
