import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

// Real ad hoc signed copies of a system binary stand in for the app's binaries; macOS only.
const script = join(dirname(fileURLToPath(import.meta.url)), "check-macos-entitlements.sh");
const macos = process.platform === "darwin";
const JIT = "com.apple.security.cs.allow-jit";
const MEMORY = "com.apple.security.cs.allow-unsigned-executable-memory";
const LIBRARY = "com.apple.security.cs.disable-library-validation";
const AUDIO_INPUT = "com.apple.security.device.audio-input";
const DEBUG = "com.apple.security.get-task-allow";

function plist(keys) {
  const body = keys.map((key) => `<key>${key}</key><true/>`).join("");
  return `<?xml version="1.0" encoding="UTF-8"?><!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd"><plist version="1.0"><dict>${body}</dict></plist>`;
}

/**
 * An app with these binaries, each signed ad hoc with its own entitlements (and the hardened runtime when asked).
 * A name starting with "Resources/" goes under Contents/Resources (the engine SDKs' native files), any other under Contents/MacOS.
 */
function app(binaries, { runtime = false } = {}) {
  const directory = mkdtempSync(join(tmpdir(), "orbyn-entitlements-"));
  const contents = join(directory, "Orbyn Engineering.app", "Contents");
  mkdirSync(join(contents, "MacOS"), { recursive: true });
  binaries = { "orbyn-engineering": [], ...binaries };
  for (const [name, keys] of Object.entries(binaries)) {
    const file = name.startsWith("Resources/") ? join(contents, name) : join(contents, "MacOS", name);
    mkdirSync(dirname(file), { recursive: true });
    copyFileSync("/usr/bin/true", file);
    const args = ["--force", "--sign", "-"];
    if (runtime) args.push("--options", "runtime");
    if (keys.length > 0) {
      const entitlements = join(directory, `${name.replaceAll("/", "_")}.plist`);
      writeFileSync(entitlements, plist(keys));
      args.push("--entitlements", entitlements);
    }
    const signed = spawnSync("codesign", [...args, file], { encoding: "utf8" });
    assert.equal(signed.status, 0, signed.stderr);
  }
  // A real bundle: an Info.plist, then the bundle's own seal over the binaries signed above (no --deep, so each
  // binary keeps its own entitlements). The main executable is the bundle's, so it takes the bundle's signature.
  const path = join(directory, "Orbyn Engineering.app");
  writeFileSync(
    join(path, "Contents", "Info.plist"),
    `<?xml version="1.0" encoding="UTF-8"?><!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd"><plist version="1.0"><dict><key>CFBundleExecutable</key><string>orbyn-engineering</string><key>CFBundleIdentifier</key><string>test.orbyn.entitlements</string><key>CFBundlePackageType</key><string>APPL</string></dict></plist>`,
  );
  const seal = ["--force", "--sign", "-", ...(runtime ? ["--options", "runtime"] : [])];
  if ((binaries["orbyn-engineering"] ?? []).length > 0) {
    seal.push("--entitlements", join(directory, "orbyn-engineering.plist"));
  }
  seal.push(path);
  assert.equal(spawnSync("codesign", seal, { encoding: "utf8" }).status, 0);
  return { directory, path };
}

function check(path, ...flags) {
  return spawnSync("bash", [script, ...flags, path], { encoding: "utf8" });
}

function run(binaries, options, ...flags) {
  const built = app(binaries, options);
  try {
    return check(built.path, ...flags);
  } finally {
    rmSync(built.directory, { recursive: true, force: true });
  }
}

test("the host may carry its three entitlements, the main app may carry audio-input, and nothing else carries any", { skip: !macos }, () => {
  const result = run({ "orbyn-engine-host": [JIT, MEMORY, LIBRARY], orbynd: [], orbyn: [], "orbyn-engineering": [AUDIO_INPUT] });
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, /Entitlements ok: 4 binaries/);
});

test("orbynd carrying audio-input fails", { skip: !macos }, () => {
  const result = run({ "orbyn-engine-host": [JIT, MEMORY, LIBRARY], orbynd: [AUDIO_INPUT] });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /orbynd carries com\.apple\.security\.device\.audio-input, which is not allowed/);
});

test("the main app carrying a host entitlement fails", { skip: !macos }, () => {
  const result = run({ "orbyn-engine-host": [JIT, MEMORY, LIBRARY], "orbyn-engineering": [AUDIO_INPUT, LIBRARY] });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /orbyn-engineering carries com\.apple\.security\.cs\.disable-library-validation, which is not allowed/);
});

const NATIVE = "Resources/sdk/node_modules/@cursor/sdk-darwin-arm64/bin/rg";

test("native files of the engine SDKs under Resources/sdk are walked and need no entitlement", { skip: !macos }, () => {
  const result = run({ "orbyn-engine-host": [JIT, MEMORY, LIBRARY], orbynd: [], [NATIVE]: [], "Resources/sdk/node_modules/@cursor/sdk/vendor/binding.node": [] });
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, /Entitlements ok: 5 binaries/);
});

test("an SDK native file with an entitlement fails, even one the host may carry", { skip: !macos }, () => {
  const result = run({ "orbyn-engine-host": [JIT, MEMORY, LIBRARY], [NATIVE]: [LIBRARY] });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /rg carries com\.apple\.security\.cs\.disable-library-validation, which is not allowed/);
});

test("an SDK native file with get-task-allow fails", { skip: !macos }, () => {
  const result = run({ "orbyn-engine-host": [JIT, MEMORY, LIBRARY], [NATIVE]: [DEBUG] });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /rg carries com\.apple\.security\.get-task-allow/);
});

test("--release fails on an SDK native file without the hardened runtime", { skip: !macos }, () => {
  const built = app({ "orbyn-engine-host": [JIT, MEMORY, LIBRARY], [NATIVE]: [] }, { runtime: true });
  try {
    // Re-sign the native file the way an ad hoc pass would, without the runtime flag, then seal the bundle again.
    const file = join(built.path, "Contents", NATIVE);
    assert.equal(spawnSync("codesign", ["--force", "--sign", "-", file], { encoding: "utf8" }).status, 0);
    assert.equal(spawnSync("codesign", ["--force", "--sign", "-", "--options", "runtime", built.path], { encoding: "utf8" }).status, 0);
    const result = check(built.path, "--release");
    assert.equal(result.status, 1);
    assert.match(result.stderr, /rg has no hardened runtime flag/);
  } finally {
    rmSync(built.directory, { recursive: true, force: true });
  }
});

test("orbynd with disable-library-validation fails", { skip: !macos }, () => {
  const result = run({ "orbyn-engine-host": [JIT, MEMORY, LIBRARY], orbynd: [LIBRARY] });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /orbynd carries com\.apple\.security\.cs\.disable-library-validation/);
});

test("get-task-allow fails on any binary, the host included", { skip: !macos }, () => {
  const result = run({ "orbyn-engine-host": [JIT, DEBUG], orbynd: [] });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /orbyn-engine-host carries com\.apple\.security\.get-task-allow/);
});

test("the host carrying an entitlement outside its three fails", { skip: !macos }, () => {
  const result = run({ "orbyn-engine-host": [JIT, "com.apple.security.cs.allow-dyld-environment-variables"], orbynd: [] });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /allow-dyld-environment-variables, which is not allowed/);
});

test("an ad hoc build without the hardened runtime passes by default and fails --release", { skip: !macos }, () => {
  const binaries = { "orbyn-engine-host": [JIT, MEMORY, LIBRARY], orbynd: [] };
  const plain = run(binaries, {});
  assert.equal(plain.status, 0, plain.stderr);
  assert.match(plain.stdout, /Hardened runtime: not checked/);
  const strict = run(binaries, {}, "--release");
  assert.equal(strict.status, 1);
  assert.match(strict.stderr, /orbynd has no hardened runtime flag/);
});

test("--release passes when every binary has the hardened runtime and only its allowed entitlements", { skip: !macos }, () => {
  const result = run({ "orbyn-engine-host": [JIT, MEMORY, LIBRARY], orbynd: [] }, { runtime: true }, "--release");
  assert.equal(result.status, 0, result.stderr);
});

test("a binary changed after signing fails the signature check", { skip: !macos }, () => {
  const built = app({ "orbyn-engine-host": [JIT, MEMORY, LIBRARY], orbynd: [] });
  try {
    const file = join(built.path, "Contents", "MacOS", "orbynd");
    const signedBytes = readFileSync(file);
    writeFileSync(file, Buffer.concat([signedBytes, Buffer.from("tampered")]));
    const result = check(built.path);
    assert.equal(result.status, 1);
    assert.match(result.stderr, /signature does not verify/);
  } finally {
    rmSync(built.directory, { recursive: true, force: true });
  }
});

test("a path that is not an app bundle is a usage error", { skip: !macos }, () => {
  assert.equal(check("/nonexistent/app.app").status, 2);
});

test("nested Resources/helpers/Orbyn Computer Use.app passes --release with runtime and no entitlements, and fails if entitled or tampered", { skip: !macos }, () => {
  const built = app({ "orbyn-engine-host": [JIT, MEMORY, LIBRARY], orbynd: [] }, { runtime: true });
  try {
    const helperApp = join(built.path, "Contents", "Resources", "helpers", "Orbyn Computer Use.app");
    const helperBin = join(helperApp, "Contents", "MacOS", "orbyn-computer-use");
    mkdirSync(join(helperApp, "Contents", "MacOS"), { recursive: true });
    copyFileSync("/usr/bin/true", helperBin);
    writeFileSync(join(helperApp, "Contents", "PkgInfo"), "APPL????");
    writeFileSync(
      join(helperApp, "Contents", "Info.plist"),
      `<?xml version="1.0" encoding="UTF-8"?><!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd"><plist version="1.0"><dict><key>CFBundleExecutable</key><string>orbyn-computer-use</string><key>CFBundleIdentifier</key><string>com.kinqsradio.orbyn.computer-use</string><key>CFBundlePackageType</key><string>APPL</string></dict></plist>`,
    );

    assert.equal(spawnSync("codesign", ["--force", "--sign", "-", "--options", "runtime", helperBin], { encoding: "utf8" }).status, 0);
    assert.equal(spawnSync("codesign", ["--force", "--sign", "-", "--options", "runtime", helperApp], { encoding: "utf8" }).status, 0);
    assert.equal(spawnSync("codesign", ["--force", "--sign", "-", "--options", "runtime", built.path], { encoding: "utf8" }).status, 0);

    const ok = check(built.path, "--release");
    assert.equal(ok.status, 0, ok.stderr);
    assert.match(ok.stdout, /Entitlements ok: 4 binaries checked\./);

    // Tamper with the nested helper bundle without re-signing the helper; nested verification must fail.
    writeFileSync(join(helperApp, "Contents", "Resources-tampered.txt"), "tampered");
    assert.equal(spawnSync("codesign", ["--force", "--sign", "-", "--options", "runtime", built.path], { encoding: "utf8" }).status, 0);
    const badSeal = check(built.path, "--release");
    assert.equal(badSeal.status, 1);
    assert.match(badSeal.stderr, /nested helper signature does not verify/);
  } finally {
    rmSync(built.directory, { recursive: true, force: true });
  }
});

// Exercise the release gate on Linux too, without a signing identity or a real host.
test("release signing and verification enforce the packaged host contract", { skip: process.platform === "win32" }, (t) => {
  const dir = mkdtempSync(join(tmpdir(), "orbyn-release-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const bundle = join(dir, "Test App.app");
  const mac = join(bundle, "Contents", "MacOS");
  const host = join(mac, "orbyn-engine-host");
  const helper = join(bundle, "Contents", "Resources", "helpers", "orbyn-engine-host");
  mkdirSync(mac, { recursive: true });
  mkdirSync(dirname(helper), { recursive: true });
  const stub = (name, body) => writeFileSync(join(dir, name), "#!/bin/bash\n" + body + "\n", { mode: 0o755 });
  stub("plutil", "echo main");
  stub("lipo", 'if [ "$1" = -archs ]; then echo "$ARCH"; else [ "$3" = "${HOST_ARCH:-$ARCH}" ]; fi');
  stub("file", 'if [ -s "$2" ]; then echo "Mach-O 64-bit executable"; else echo empty; fi');
  stub("codesign", [
    'case "$1" in',
    '  -dv) echo "flags=0x10000(runtime)" ;;',
    '  -d) case "$4" in',
    '    */MacOS/orbyn-engine-host) echo "$PLIST"; exit "$EXTRACT" ;;',
    '    */helpers/*) printf "%s" "$HELPER" ;;',
    '  esac ;;',
    '  --force) echo "$@" >> "$LOG" ;;',
    'esac',
  ].join("\n"));
  writeFileSync(join(mac, "main"), "binary");
  writeFileSync(helper, "binary");
  const keys = [JIT, MEMORY, LIBRARY];
  const log = join(dir, "sign.log");
  function runGate(env = {}, sign = false) {
    return spawnSync("bash", sign ? [join(dirname(script), "sign-macos-release.sh"), bundle] : [script, "--release", bundle], {
      encoding: "utf8",
      env: { PATH: dir + ":" + process.env.PATH, ARCH: "arm64", PLIST: plist(keys), EXTRACT: "0", LOG: log, ...env },
    });
  }
  for (const sign of [false, true]) {
    assert.equal(runGate({}, sign).status, 1, "missing arm64 host");
  }
  writeFileSync(host, "", { mode: 0o755 });
  assert.equal(runGate().status, 1, "empty arm64 host");
  const intel = runGate({ ARCH: "x86_64" }, true);
  assert.equal(intel.status, 0, intel.stderr);
  assert.doesNotMatch(readFileSync(log, "utf8"), /engine-host\/entitlements/);
  writeFileSync(host, "binary");
  assert.equal(runGate({ HOST_ARCH: "x86_64" }).status, 1, "Intel host in an arm64 app");
  const valid = runGate({}, true);
  assert.equal(valid.status, 0, valid.stderr);
  assert.match(readFileSync(log, "utf8"), /engine-host\/entitlements\.plist .*\/MacOS\/orbyn-engine-host/);
  const release = { APPLE_SIGNING_IDENTITY: "Developer ID test fixture", SENTINEL: "private" };
  writeFileSync(host, '#!/bin/bash\nexit 0\n');
  assert.equal(runGate(release, true).status, 1, "a silent signed host is not ready");
  writeFileSync(host, '#!/bin/bash\n[ "$1" = fake ] && [ -z "$SENTINEL" ] || exit 1\necho \'{"type":"hello","family":"fake","protocol":1}\'\n');
  const started = runGate(release, true);
  assert.equal(started.status, 0, started.stderr);
  for (const key of keys) {
    assert.equal(runGate({ PLIST: plist(keys.filter((item) => item !== key)) }).status, 1, key);
  }
  for (const value of ["<false/>", "<integer>1</integer>", "<string>true</string>"]) {
    assert.equal(runGate({ PLIST: plist(keys).replace("<true/>", value) }).status, 1, value);
  }
  for (const env of [{ PLIST: "" }, { PLIST: "invalid" }, { EXTRACT: "1" }, { HELPER: plist(keys) }, { PLIST: plist([...keys, DEBUG]) }]) {
    assert.equal(runGate(env).status, 1, JSON.stringify(env));
  }
});
