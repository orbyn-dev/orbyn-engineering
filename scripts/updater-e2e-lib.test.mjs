import assert from "node:assert/strict";
import { mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";

import {
  parseUpdaterE2eArgs,
  readService,
  startUpdateServer,
  tracker,
} from "./updater/e2e-common.mjs";
import {
  executableName,
  isSignatureRejection,
  isVersionBindingRejection,
  latestManifest,
  namesVersion,
  readPlistString,
  relaunchUserEnv,
  withRelaunchEnvironment,
  serviceVersion,
  shortVersion,
  windowsBundle,
} from "./updater-e2e-lib.mjs";

const PLIST = `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key>
  <string>orbyn-engineering</string>
  <key>CFBundleShortVersionString</key>
  <string>0.1.1</string>
  <key>CFBundleDisplayName</key>
  <string>Orbyn &amp; Friends</string>
</dict>
</plist>`;

test("latestManifest builds the static darwin-aarch64 shape the updater parses", () => {
  const manifest = latestManifest({
    version: " 0.1.1 ",
    notes: "A throwaway release.",
    pubDate: "2026-01-02T03:04:05Z",
    signature: " c2lnbmF0dXJl\n",
    url: "http://127.0.0.1:4567/Orbyn%20Engineering.app.tar.gz",
  });
  assert.deepEqual(manifest, {
    version: "0.1.1",
    notes: "A throwaway release.",
    pub_date: "2026-01-02T03:04:05Z",
    platforms: {
      "darwin-aarch64": {
        signature: "c2lnbmF0dXJl",
        url: "http://127.0.0.1:4567/Orbyn%20Engineering.app.tar.gz",
      },
    },
  });
});

test("latestManifest takes another platform target and defaults the notes", () => {
  const manifest = latestManifest({
    version: "1.0.0",
    pubDate: "2026-01-02T03:04:05Z",
    signature: "sig",
    url: "https://example.test/app.tar.gz",
    target: "windows-x86_64",
  });
  assert.deepEqual(Object.keys(manifest.platforms), ["windows-x86_64"]);
  assert.equal(manifest.notes, "");
});

test("latestManifest refuses an empty signature, version, date, target or non-http URL", () => {
  const valid = {
    version: "0.1.1",
    pubDate: "2026-01-02T03:04:05Z",
    signature: "sig",
    url: "http://127.0.0.1:1/app.tar.gz",
  };
  assert.throws(() => latestManifest({ ...valid, signature: "  " }), /signature/);
  assert.throws(() => latestManifest({ ...valid, version: "" }), /version/);
  assert.throws(() => latestManifest({ ...valid, pubDate: " " }), /pub_date/);
  assert.throws(() => latestManifest({ ...valid, target: "" }), /target/);
  assert.throws(() => latestManifest({ ...valid, url: "file:///tmp/app.tar.gz" }), /http/);
  assert.throws(() => latestManifest({ ...valid, url: "not a url" }), /absolute/);
});

test("readPlistString reads the real XML shape and decodes entities", () => {
  assert.equal(readPlistString(PLIST, "CFBundleExecutable"), "orbyn-engineering");
  assert.equal(readPlistString(PLIST, "CFBundleDisplayName"), "Orbyn & Friends");
  assert.equal(readPlistString(PLIST, "Missing"), undefined);
});

test("shortVersion and executableName name what an installed .app runs", () => {
  assert.equal(shortVersion(PLIST), "0.1.1");
  assert.equal(executableName(PLIST), "orbyn-engineering");
});

test("readPlistString tolerates spacing and returns an undefined version when the key is absent", () => {
  assert.equal(readPlistString("<dict><key> CFBundleShortVersionString </key> <string> 2.0.0 </string></dict>", "CFBundleShortVersionString"), "2.0.0");
  assert.equal(shortVersion("<dict><key>CFBundleExecutable</key><string>app</string></dict>"), undefined);
});

test("serviceVersion reports the /api/info version and refuses an answer without one", () => {
  assert.equal(serviceVersion({ version: "0.1.1" }), "0.1.1");
  assert.equal(serviceVersion({ version: " 0.1.1 " }), "0.1.1");
  assert.throws(() => serviceVersion({}), /did not report a version/);
  assert.throws(() => serviceVersion({ version: " " }), /did not report a version/);
  assert.throws(() => serviceVersion({ version: 1 }), /did not report a version/);
  assert.throws(() => serviceVersion(null), /did not report a version/);
});

test("a signature rejection names the signature or key, not a download failure", () => {
  assert.equal(isSignatureRejection("The signature was created with a different key than the one provided"), true);
  assert.equal(isSignatureRejection("The signature verification failed"), true);
  assert.equal(isSignatureRejection("Unexpected key id: expected AB, got CD"), true);
  assert.equal(isSignatureRejection("error sending request for url (http://127.0.0.1:1/x)"), false);
  assert.equal(isSignatureRejection("Could not fetch a valid release JSON from the remote"), false);
  assert.equal(isSignatureRejection(undefined), false);
});

test("a version binding rejection names the signed and the announced version", () => {
  const message = "The update was signed for version 0.1.1 but the update endpoint announced version 0.1.2. The endpoint response may have been tampered with.";
  assert.equal(isVersionBindingRejection(message, "0.1.1", "0.1.2"), true);
  assert.equal(isVersionBindingRejection(message, "0.1.1", "0.1.3"), false);
  assert.equal(isVersionBindingRejection("The signature verification failed", "0.1.1", "0.1.2"), false);
  assert.equal(isVersionBindingRejection(null, "0.1.1", "0.1.2"), false);
});

test("windowsBundle makes the setup itself the updater artifact and reads a zipped one when present", () => {
  const names = [
    "Orbyn Engineering Updater E2E_0.1.0_x64-setup.exe",
    "Orbyn Engineering Updater E2E_0.1.0_x64-setup.exe.sig",
  ];
  assert.deepEqual(windowsBundle(names, "0.1.0"), {
    setup: "Orbyn Engineering Updater E2E_0.1.0_x64-setup.exe",
    artifact: "Orbyn Engineering Updater E2E_0.1.0_x64-setup.exe",
    signature: "Orbyn Engineering Updater E2E_0.1.0_x64-setup.exe.sig",
  });
  const zipped = [
    ...names,
    "Orbyn Engineering Updater E2E_0.1.0_x64-setup.nsis.zip",
    "Orbyn Engineering Updater E2E_0.1.0_x64-setup.nsis.zip.sig",
  ];
  assert.equal(windowsBundle(zipped, "0.1.0").artifact, "Orbyn Engineering Updater E2E_0.1.0_x64-setup.nsis.zip");
  assert.throws(() => windowsBundle(names, "0.1.1"), /expected one NSIS setup/);
  assert.throws(() => windowsBundle([], "0.1.0"), /an empty directory/);
  assert.throws(() => windowsBundle(["only.zip"], " "), /needs a version/);
  assert.throws(() => windowsBundle("nope", "0.1.0"), /listing/);
});

test("namesVersion accepts the zero-padded PE form and refuses another version", () => {
  assert.equal(namesVersion("0.1.1", "0.1.1"), true);
  assert.equal(namesVersion("0.1.1.0", "0.1.1"), true);
  assert.equal(namesVersion("0.1.0.0", "0.1.1"), false);
  assert.equal(namesVersion("0.1.1", "0.1.0"), false);
  assert.equal(namesVersion("1.0.0", "0.1.1"), false);
  assert.equal(namesVersion(undefined, "0.1.1"), false);
  assert.equal(namesVersion("0.1.1", undefined), false);
});

test("relaunchUserEnv carries only the sandbox ORBYN_* variables for an elevated relaunch", () => {
  const set = relaunchUserEnv({
    HOME: "/sandbox/home",
    PATH: "/bin",
    ORBYN_DATA_DIR: "/sandbox/data",
    ORBYN_DEV_DISABLE_PERSON_KEY: "1",
    ORBYN_OFFLINE: undefined,
    OTHER: "x",
  });
  assert.deepEqual(set, {
    ORBYN_DATA_DIR: "/sandbox/data",
    ORBYN_DEV_DISABLE_PERSON_KEY: "1",
  });
});

test("restores the profile even when setup or cleanup throws", async () => {
  for (const failure of ["setup", "uninstall", "restore"]) {
    const original = { ORBYN_DATA_DIR: "original" };
    const sandbox = { ORBYN_DATA_DIR: "sandbox" };
    let profile = original;
    const replace = (next) => {
      profile = next;
      if (failure === "setup" && next === sandbox) throw new Error("setup");
      if (failure === "restore" && next === original) throw new Error("restore");
    };
    await assert.rejects(withRelaunchEnvironment(() => profile, replace, sandbox, async () => {
      assert.equal(profile, sandbox);
      if (failure === "uninstall") throw new Error("uninstall");
    }), { message: failure });
    assert.equal(profile, original);
  }
});

test("silently incomplete restoration fails without printing profile values", async () => {
  let profile = { ORBYN_TEST: "private" };
  await assert.rejects(withRelaunchEnvironment(() => profile, next => {
    if (!next.ORBYN_TEST) profile = next;
  }, {}, async () => {}), { message: "Relaunch environment restoration failed" });
});

test("parseUpdaterE2eArgs parses --keep, --reuse and rejects unknown flags", (t) => {
  const dir = mkdtempSync(join(tmpdir(), "orbyn-updater-args-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  assert.deepEqual(parseUpdaterE2eArgs([], "scripts/updater-e2e-macos.mjs"), { keep: false, reuse: null });
  assert.deepEqual(parseUpdaterE2eArgs(["--keep", "--reuse", dir], "scripts/updater-e2e-macos.mjs"), {
    keep: true,
    reuse: realpathSync(dir),
  });
  let exitCode = null;
  assert.throws(
    () => parseUpdaterE2eArgs(["--bogus"], "scripts/updater-e2e-macos.mjs", { exit: (code) => { exitCode = code; } }),
    /unknown argument: --bogus/,
  );
  assert.equal(exitCode, 2);
});

test("startUpdateServer serves latest.json and the configured archive over loopback", async (t) => {
  const srv = await startUpdateServer({ port: 0, contentType: "application/gzip", log: false });
  t.after(() => srv.close());
  const base = `http://127.0.0.1:${srv.port}`;
  assert.equal((await fetch(`${base}/latest.json`)).status, 503);
  srv.setManifest({ version: "0.1.1" });
  srv.setArchive(Buffer.from("archive-bytes"), "App.app.tar.gz");
  const latest = await fetch(`${base}/latest.json`);
  assert.equal(latest.status, 200);
  assert.deepEqual(await latest.json(), { version: "0.1.1" });
  assert.equal(srv.counts.latest, 1);
  const archive = await fetch(`${base}/App.app.tar.gz`);
  assert.equal(archive.status, 200);
  assert.equal(archive.headers.get("content-type"), "application/gzip");
  assert.equal(await archive.text(), "archive-bytes");
  assert.equal((await fetch(`${base}/missing`)).status, 404);
  assert.equal((await fetch(`${base}/latest.json`, { method: "POST" })).status, 405);
});

test("readService and tracker read service.json and format distinct phases", (t) => {
  const dir = mkdtempSync(join(tmpdir(), "orbyn-updater-svc-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  assert.equal(readService({ ORBYN_DATA_DIR: dir }), null);
  writeFileSync(join(dir, "service.json"), JSON.stringify({ url: "http://127.0.0.1:1234", token: "tok" }));
  assert.deepEqual(readService({ ORBYN_DATA_DIR: dir }), { url: "http://127.0.0.1:1234", token: "tok" });
  const track = tracker();
  assert.equal(track.format(), "none observed");
  track.observe({ phase: "idle" });
  track.observe({ phase: "idle" });
  track.observe({ phase: "downloading", failed_phase: "downloading" });
  assert.equal(track.format(), "idle -> downloading (failed: downloading)");
});
