import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import {
  HELPER_APP_NAME,
  HELPER_BUNDLE_ID,
  HELPER_DISPLAY_NAME,
  HELPER_EXECUTABLE,
  HELPER_ICON_FILE,
  HELPER_MIN_MACOS,
  HELPER_PACKAGE,
  HELPER_PKG_INFO,
  isMacOsTarget,
  PLACEHOLDER_TEXT,
  renderHelperInfoPlist,
  stageComputerUseHelper,
  USAGE_DESCRIPTIONS,
} from "./build-computer-use-helper.mjs";

const macos = process.platform === "darwin";

function makeTempRoot() {
  return mkdtempSync(join(tmpdir(), "orbyn-helper-pkg-"));
}

function writeFixtureRepo(root, { version = "0.1.0", dedicatedIcon = false } = {}) {
  const tauriDir = join(root, "desktop", "src-tauri");
  const iconsDir = join(tauriDir, "icons");
  mkdirSync(iconsDir, { recursive: true });
  writeFileSync(join(tauriDir, "tauri.conf.json"), JSON.stringify({ version }));
  writeFileSync(join(iconsDir, "icon.icns"), "synthetic-main-icns");
  if (dedicatedIcon) {
    writeFileSync(join(iconsDir, HELPER_ICON_FILE), "synthetic-helper-icns");
  }
}

test("isMacOsTarget distinguishes darwin triples from Windows and Linux", () => {
  assert.equal(isMacOsTarget("aarch64-apple-darwin"), true);
  assert.equal(isMacOsTarget("x86_64-apple-darwin"), true);
  assert.equal(isMacOsTarget("x86_64-pc-windows-msvc"), false);
  assert.equal(isMacOsTarget("x86_64-unknown-linux-gnu"), false);
  assert.equal(isMacOsTarget(""), false);
});

test("renderHelperInfoPlist emits all required bundle keys, LSUIElement, and usage descriptions", () => {
  const plist = renderHelperInfoPlist({ version: "1.2.3" });

  assert.match(plist, new RegExp(`<key>CFBundleIdentifier</key>\\s*<string>${HELPER_BUNDLE_ID}</string>`));
  assert.match(plist, new RegExp(`<key>CFBundleName</key>\\s*<string>${HELPER_DISPLAY_NAME}</string>`));
  assert.match(plist, new RegExp(`<key>CFBundleDisplayName</key>\\s*<string>${HELPER_DISPLAY_NAME}</string>`));
  assert.match(plist, new RegExp(`<key>CFBundleExecutable</key>\\s*<string>${HELPER_EXECUTABLE}</string>`));
  assert.match(plist, new RegExp(`<key>CFBundleIconFile</key>\\s*<string>${HELPER_ICON_FILE}</string>`));
  assert.match(plist, /<key>CFBundlePackageType<\/key>\s*<string>APPL<\/string>/);
  assert.match(plist, /<key>CFBundleShortVersionString<\/key>\s*<string>1\.2\.3<\/string>/);
  assert.match(plist, /<key>CFBundleVersion<\/key>\s*<string>1\.2\.3<\/string>/);
  assert.match(plist, new RegExp(`<key>LSMinimumSystemVersion</key>\\s*<string>${HELPER_MIN_MACOS}</string>`));
  assert.match(plist, /<key>LSUIElement<\/key>\s*<true\/>/);
  assert.match(plist, /<key>NSHighResolutionCapable<\/key>\s*<true\/>/);

  for (const [key, description] of Object.entries(USAGE_DESCRIPTIONS)) {
    assert.ok(plist.includes(`<key>${key}</key>`), `missing key ${key}`);
    assert.ok(plist.includes(`<string>${description}</string>`), `missing description for ${key}`);
  }
});

test("renderHelperInfoPlist validates with plutil -lint on macOS", { skip: !macos }, () => {
  const dir = makeTempRoot();
  try {
    const plistPath = join(dir, "Info.plist");
    writeFileSync(plistPath, renderHelperInfoPlist({ version: "0.1.0" }));
    const lint = spawnSync("plutil", ["-lint", plistPath], { encoding: "utf8" });
    assert.equal(lint.status, 0, lint.stderr || lint.stdout);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("renderHelperInfoPlist rejects empty versions and escapes XML characters", () => {
  assert.throws(() => renderHelperInfoPlist({ version: "" }), /non-empty version/);
  const plist = renderHelperInfoPlist({ version: "0.1.0-rc<1>&2" });
  assert.ok(plist.includes("<string>0.1.0-rc&lt;1&gt;&amp;2</string>"));
});

for (const target of ["x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu"]) {
  test(`non-macOS target (${target}) stages README.txt placeholder without running cargo`, () => {
    const root = makeTempRoot();
    try {
      const staleApp = join(root, "build", "helpers", HELPER_APP_NAME);
      mkdirSync(staleApp, { recursive: true });
      let cargoInvoked = false;

      const result = stageComputerUseHelper({
        root,
        target,
        profile: "release",
        execFile: () => {
          cargoInvoked = true;
        },
      });

      assert.equal(cargoInvoked, false);
      assert.equal(result.staged, false);
      assert.equal(result.reason, "non-macos-target");
      assert.equal(existsSync(staleApp), false);
      const readmePath = join(root, "build", "helpers", "README.txt");
      assert.equal(existsSync(readmePath), true);
      assert.equal(readFileSync(readmePath, "utf8"), PLACEHOLDER_TEXT);
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });
}

test("macOS target builds helper with cargo and assembles full .app bundle layout", () => {
  const root = makeTempRoot();
  const customTargetDir = join(root, "custom-target");
  try {
    writeFixtureRepo(root, { version: "0.4.2" });
    const target = "aarch64-apple-darwin";
    const profile = "ci-release";
    const invocations = [];

    const result = stageComputerUseHelper({
      root,
      target,
      profile,
      flags: { RUSTFLAGS: "-D warnings" },
      env: { CARGO_TARGET_DIR: customTargetDir },
      signAdHoc: false,
      execFile: (command, args, opts) => {
        invocations.push({ command, args, opts });
        const outBin = join(customTargetDir, target, profile, HELPER_EXECUTABLE);
        mkdirSync(join(customTargetDir, target, profile), { recursive: true });
        writeFileSync(outBin, "#!/bin/sh\nexit 0\n");
      },
    });

    assert.equal(invocations.length, 1);
    assert.equal(invocations[0].command, "cargo");
    assert.deepEqual(invocations[0].args, [
      "build",
      "--profile",
      profile,
      "-p",
      HELPER_PACKAGE,
      "--bin",
      HELPER_EXECUTABLE,
      "--target",
      target,
    ]);
    assert.equal(invocations[0].opts.cwd, root);
    assert.equal(invocations[0].opts.env.RUSTFLAGS, "-D warnings");

    assert.equal(result.staged, true);
    assert.equal(result.version, "0.4.2");
    assert.equal(result.appPath, join(root, "build", "helpers", HELPER_APP_NAME));

    const binStat = statSync(result.executablePath);
    if (process.platform !== "win32") {
      assert.equal(binStat.mode & 0o777, 0o755);
    }
    assert.equal(readFileSync(result.pkgInfoPath, "utf8"), HELPER_PKG_INFO);
    assert.equal(readFileSync(result.iconPath, "utf8"), "synthetic-main-icns");

    const plist = readFileSync(result.infoPlistPath, "utf8");
    assert.match(plist, /<key>CFBundleShortVersionString<\/key>\s*<string>0\.4\.2<\/string>/);
    assert.match(plist, /<key>LSUIElement<\/key>\s*<true\/>/);
    assert.equal(existsSync(join(root, "build", "helpers", "README.txt")), false);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("prefers dedicated OrbynComputerUse.icns when present in desktop/src-tauri/icons", () => {
  const root = makeTempRoot();
  try {
    writeFixtureRepo(root, { version: "0.1.0", dedicatedIcon: true });
    const fakeBin = join(root, "fake-bin");
    writeFileSync(fakeBin, "binary");

    const result = stageComputerUseHelper({
      root,
      target: "aarch64-apple-darwin",
      binaryPath: fakeBin,
      signAdHoc: false,
    });

    assert.equal(readFileSync(result.iconPath, "utf8"), "synthetic-helper-icns");
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});
