import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readdirSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const installer = fileURLToPath(new URL("./install-local-app.sh", import.meta.url));
const helperName = "Orbyn Computer Use.app";
const run = (cmd, ...args) => execFileSync(cmd, args, { stdio: "pipe" });
const sign = app => run("/usr/bin/codesign", "--force", "--sign", "-", app);

function bundle(app, executable, id, version) {
  const contents = join(app, "Contents");
  mkdirSync(join(contents, "MacOS"), { recursive: true });
  copyFileSync("/usr/bin/true", join(contents, "MacOS", executable));
  writeFileSync(join(contents, "Info.plist"), `<?xml version="1.0"?>
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>com.kinqsradio.orbyn.${id}</string>
<key>CFBundleExecutable</key><string>${executable}</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleVersion</key><string>${version}</string>
</dict></plist>`);
  sign(app);
}

test("local installer only replaces a matching managed helper", { skip: process.platform !== "darwin" }, t => {
  const root = mkdtempSync(join(tmpdir(), "orbyn-install-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const source = join(root, "build.app");
  const embedded = join(source, "Contents/Resources/helpers", helperName);
  const apps = join(root, "Applications");
  const dest = join(apps, "Orbyn Engineering.app");
  const helper = join(apps, helperName);
  const install = () => run("/bin/bash", installer, "--no-quit", "--src", source, "--dest", dest);
  const build = version => {
    bundle(embedded, "orbyn-computer-use", "computer-use", version);
    bundle(source, "engineering", "engineering", version);
  };
  build(1);
  install();
  run("diff", "-qr", embedded, helper);
  install();
  build(2);
  install();
  run("diff", "-qr", embedded, helper);
  assert.deepEqual(readdirSync(apps).sort(), [helperName, "Orbyn Engineering.app"]);

  bundle(helper, "orbyn-computer-use", "computer-use", 3);
  assert.throws(install, /refusing to replace unmanaged helper/);
  assert.equal(run("/usr/libexec/PlistBuddy", "-c", "Print :CFBundleVersion",
    join(helper, "Contents/Info.plist")).toString().trim(), "3");
  rmSync(helper, { recursive: true });
  symlinkSync(embedded, helper);
  assert.throws(install, /unsafe helper destination/);
});
