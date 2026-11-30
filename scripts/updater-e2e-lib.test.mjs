import assert from "node:assert/strict";
import test from "node:test";

import {
  executableName,
  latestManifest,
  readPlistString,
  serviceVersion,
  shortVersion,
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
