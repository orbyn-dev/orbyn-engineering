// Tests for the DeepSeek Harness pin, the runtime stage verifier and the
// upstream comparison. No network: every case runs on synthetic fixtures.
import assert from "node:assert/strict";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import {
  PROFILE,
  RUNTIME_SCHEMA,
  formatFilesManifest,
  parseFilesManifest,
  patchesDigest,
  readPin,
  satisfiesRange,
  sha256Bytes,
  verifyRuntimeDir,
  writeRuntimeManifest,
} from "./lib.mjs";
import { comparePin, summarizeUpstream } from "./check-upstream.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, "../..");
const PIN_PATH = join(root, "scripts", "deepseek-pin.json");
const { pin, active } = readPin(PIN_PATH);

function tempDir() {
  return mkdtempSync(join(tmpdir(), "deepseek-lib-test-"));
}

/** A minimal valid stage, its manifest built from the active pin. */
function makeStage({ dir = tempDir(), platform = process.platform, arch = process.arch, nodeVersion = active.toolchain.node.build, manifest = {}, files = {} } = {}) {
  mkdirSync(join(dir, "app", "lib"), { recursive: true });
  mkdirSync(join(dir, "node", "bin"), { recursive: true });
  const consumerLock = active.consumerLocks?.[`${platform}-${arch}`];
  const defaults = {
    LICENSE: "MIT License\n",
    "THIRD_PARTY_NOTICES.md": "# Third-party notices\n",
    "NOTICE.md": "# DeepSeek Harness in Orbyn\n",
    "SOURCE_MANIFEST.json": JSON.stringify({ schemaVersion: 1, build: { consumerLockfileSha256: consumerLock?.sha256 ?? null } }, null, 2) + "\n",
    "runtime-packages.json": JSON.stringify({ closure: { consumerLockfileSha256: consumerLock?.sha256 ?? null } }, null, 2) + "\n",
    "node/LICENSE": "Node.js license\n",
    "node/bin/node": "node-binary-placeholder\n",
    "app/lib/bin.js": "// entry\n",
    ...files,
  };
  for (const [path, text] of Object.entries(defaults)) writeFileSync(join(dir, ...path.split("/")), text);
  const runtime = {
    product: "deepseek-harness",
    profile: PROFILE,
    platform,
    arch,
    upstream: {
      repository: pin.repository,
      tag: active.tag,
      commit: active.commit,
      version: active.version,
      sourceSha256: active.source.sha256,
      lockfileSha256: active.lockfile.sha256,
      patchesDigest: patchesDigest(active.patches),
    },
    entry: "app/lib/bin.js",
    nodeExecutable: "node/bin/node",
    node: { version: nodeVersion, executable: "node/bin/node", engines: active.toolchain.node.engines },
    filesManifest: "runtime.files.sha256",
    ...manifest,
  };
  return { dir, manifest: writeRuntimeManifest(dir, runtime) };
}

test("the active pin names the rc.4 candidate revision and records every checksum", () => {
  assert.equal(pin.schemaVersion, 1);
  assert.equal(pin.active, "candidate");
  assert.equal(pin.pins.production, null, "production is qualified separately from the candidate");
  assert.equal(active.tag, "dsh-v0.3.0-rc.4");
  assert.equal(active.commit, "22a53e17f6b4c38096bfa655da76c46f2f9887b3");
  assert.equal(active.version, "0.3.0-rc.4");
  assert.equal(active.productionQualified, false);
  assert.equal(active.source.bytes, 57082482);
  assert.match(active.source.sha256, /^[0-9a-f]{64}$/);
  assert.match(active.lockfile.sha256, /^[0-9a-f]{64}$/);
  assert.equal(active.lockfile.path, "pnpm-lock.yaml");
  assert.equal(active.toolchain.pnpm.packageManager, "pnpm@11.28.5");
  assert.equal(active.toolchain.node.engines, "^24.22.3 || >=26.13.1");
  assert.deepEqual(active.patches, []);
  assert.equal(pin.runtime.profile, "acp");
  assert.equal(pin.runtime.manifest, "runtime.json");
});

test("the pin file is structurally validated", () => {
  const dir = tempDir();
  try {
    const bad = JSON.parse(JSON.stringify(pin));
    bad.pins.candidate.commit = "not-a-commit";
    const path = join(dir, "bad.json");
    writeFileSync(path, JSON.stringify(bad));
    assert.throws(() => readPin(path), /commit must be 40 lowercase hex/);
    const qualified = JSON.parse(JSON.stringify(pin));
    qualified.pins.candidate.productionQualified = true;
    writeFileSync(path, JSON.stringify(qualified));
    assert.throws(() => readPin(path), /qualified without qualifiedAt/);
    const missing = JSON.parse(JSON.stringify(pin));
    missing.active = "production";
    writeFileSync(path, JSON.stringify(missing));
    assert.throws(() => readPin(path), /active pin production is missing/);
    for (const [field, value, expected] of [
      ["checkedAt", "17 Dec 2026", /upstreamCheck\.checkedAt must be a YYYY-MM-DD date/],
      ["latestTag", "v0.3.0-rc.4", /upstreamCheck\.latestTag is not a dsh release tag/],
      ["latestTagCommit", "22a53e17", /upstreamCheck\.latestTagCommit must be 40 lowercase hex/],
      ["master", "9e7a0955", /upstreamCheck\.master must be 40 lowercase hex/],
      ["masterDate", "2026-13-40", /upstreamCheck\.masterDate must be a YYYY-MM-DD date/],
    ]) {
      const badCheck = JSON.parse(JSON.stringify(pin));
      badCheck.upstreamCheck[field] = value;
      writeFileSync(path, JSON.stringify(badCheck));
      assert.throws(() => readPin(path), expected, field);
    }
    for (const [mutate, expected] of [
      [(candidate) => { delete candidate.consumerLocks["win32-arm64"]; }, /win32-arm64 is missing/],
      [(candidate) => { candidate.consumerLocks["darwin-arm64"].file = "elsewhere/lock.yaml.gz"; }, /must be a compressed lock/],
      [(candidate) => { candidate.consumerLocks["darwin-arm64"].sha256 = "not-a-hash"; }, /sha256 must be 64 lowercase hex/],
      [(candidate) => { candidate.consumerLocks["linux-x64"] = { file: "scripts/deepseek/locks/x.yaml.gz", sha256: "0".repeat(64) }; }, /unknown target linux-x64/],
      [(candidate) => { candidate.consumerLocks = null; }, /consumerLocks must be an object/],
    ]) {
      const badLocks = JSON.parse(JSON.stringify(pin));
      mutate(badLocks.pins.candidate);
      writeFileSync(path, JSON.stringify(badLocks));
      assert.throws(() => readPin(path), expected);
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("the recorded upstream check matches the rc.4 pin and names the reviewed master ref", () => {
  const check = pin.upstreamCheck;
  assert.equal(check.checkedAt, "2026-12-18");
  assert.equal(check.latestTag, "dsh-v0.3.0-rc.4", "the latest upstream tag is recorded and pinned");
  assert.equal(check.latestTagCommit, "22a53e17f6b4c38096bfa655da76c46f2f9887b3");
  assert.equal(check.latestTagDate, "2026-12-17");
  assert.equal(check.master, "9e7a0955611d0ce6ad198b8b750cbb90ee1d120b");
  assert.equal(check.masterDate, "2026-12-17");
  // The check is a snapshot beside the pin, and the upgrade moved both together.
  assert.equal(active.tag, "dsh-v0.3.0-rc.4");
  assert.equal(active.commit, "22a53e17f6b4c38096bfa655da76c46f2f9887b3");
  assert.equal(active.version, "0.3.0-rc.4");
  assert.equal(active.source.bytes, 57082482);
  assert.equal(active.source.sha256, "4f3ae18dac90c33240c88646e0be4e5e70f92e442d7ba7f29f704c1fb2157b8b");
  const report = comparePin(active, {
    latest: { tag: check.latestTag, version: "0.3.0-rc.4", commit: check.latestTagCommit },
    master: check.master,
  });
  assert.equal(report.status.tagMatchesLatest, true);
  assert.equal(report.status.newerTag, null);
  assert.equal(report.status.masterAhead, true);
  assert.equal(report.status.productionReady, false);
});

test("the node engines range is enforced for candidate and production builds", () => {
  const range = active.toolchain.node.engines;
  for (const good of ["24.22.3", "24.22.4", "24.99.0", "26.13.1", "26.14.0", "27.0.0"]) {
    assert.equal(satisfiesRange(good, range), true, good);
  }
  for (const bad of ["22.22.1", "24.22.2", "24.21.9", "25.0.0", "26.13.0", "26.0.0", "v25.9.9"]) {
    assert.equal(satisfiesRange(bad, range), false, bad);
  }
  assert.equal(satisfiesRange("1.2.3", "^1.2.0"), true);
  assert.equal(satisfiesRange("2.0.0", "^1.2.0"), false);
});

test("the files manifest round-trips and rejects malformed lines", () => {
  const text = formatFilesManifest(new Map([["b.txt", "1".repeat(64)], ["a.txt", "2".repeat(64)]]));
  assert.equal(text, `${"2".repeat(64)}  a.txt\n${"1".repeat(64)}  b.txt\n`);
  assert.deepEqual([...parseFilesManifest(text).keys()], ["a.txt", "b.txt"]);
  assert.throws(() => parseFilesManifest("bad line\n"), /malformed/);
  assert.throws(() => parseFilesManifest(`${"1".repeat(64)}  a\n${"1".repeat(64)}  a\n`), /twice/);
});

test("a staged runtime verifies, and every alteration is named", () => {
  const { dir, manifest } = makeStage();
  try {
    const verified = verifyRuntimeDir(dir, { pin: active, platform: process.platform, arch: process.arch });
    assert.equal(verified.manifest.fileCount, manifest.fileCount);
    assert.equal(verified.manifest.entry, "app/lib/bin.js");
    assert.equal(verified.entryPath, join(dir, "app", "lib", "bin.js"));
    assert.equal(verified.nodePath, join(dir, "node", "bin", "node"));
    assert.equal(verified.listed.size, manifest.fileCount);

    // An altered byte in any file.
    writeFileSync(join(dir, "app", "lib", "bin.js"), "// tampered\n");
    assert.throws(() => verifyRuntimeDir(dir, { pin: active }), /app\/lib\/bin\.js was altered/);
    writeFileSync(join(dir, "app", "lib", "bin.js"), "// entry\n");
    assert.ok(verifyRuntimeDir(dir, { pin: active }));

    // A missing file.
    rmSync(join(dir, "node", "LICENSE"));
    assert.throws(() => verifyRuntimeDir(dir, { pin: active }), /missing node\/LICENSE/);
    writeFileSync(join(dir, "node", "LICENSE"), "Node.js license\n");
    writeRuntimeManifest(dir, manifest);

    // An unlisted file.
    writeFileSync(join(dir, "app", "lib", "evil.js"), "// extra\n");
    assert.throws(() => verifyRuntimeDir(dir, { pin: active }), /unlisted file app\/lib\/evil\.js/);
    rmSync(join(dir, "app", "lib", "evil.js"));
    assert.ok(verifyRuntimeDir(dir, { pin: active }));

    // A missing required notice.
    rmSync(join(dir, "NOTICE.md"));
    writeRuntimeManifest(dir, manifest);
    assert.throws(() => verifyRuntimeDir(dir, { pin: active }), /missing required notice NOTICE\.md/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("a stage built from another pin or platform is refused", () => {
  const { dir } = makeStage();
  try {
    const other = JSON.parse(JSON.stringify(active));
    other.commit = "0".repeat(40);
    other.tag = "dsh-v9.9.9";
    other.version = "9.9.9";
    assert.throws(() => verifyRuntimeDir(dir, { pin: other }), /not the active pin/);
    assert.throws(() => verifyRuntimeDir(dir, { pin: active, platform: "win32", arch: "x64" }), /is for .* not win32-x64/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("a stage whose consumer lock differs from the pin is refused", () => {
  // Consumer locks are pinned for the platforms Orbyn ships; exercise one of them on every runner.
  const platform = "darwin";
  const arch = "arm64";
  const { dir, manifest } = makeStage({ platform, arch });
  try {
    const sourcePath = join(dir, "SOURCE_MANIFEST.json");
    const packagesPath = join(dir, "runtime-packages.json");
    const source = readFileSync(sourcePath, "utf8");
    const packages = readFileSync(packagesPath, "utf8");
    writeFileSync(sourcePath, JSON.stringify({ ...JSON.parse(source), build: { consumerLockfileSha256: "0".repeat(64) } }, null, 2) + "\n");
    writeRuntimeManifest(dir, manifest);
    assert.throws(() => verifyRuntimeDir(dir, { pin: active, platform, arch }), /SOURCE_MANIFEST\.json consumerLockfileSha256 .* not the pinned consumer lock/);
    writeFileSync(sourcePath, source);
    writeFileSync(packagesPath, JSON.stringify({ ...JSON.parse(packages), closure: { consumerLockfileSha256: "0".repeat(64) } }, null, 2) + "\n");
    writeRuntimeManifest(dir, manifest);
    assert.throws(() => verifyRuntimeDir(dir, { pin: active, platform, arch }), /runtime-packages\.json consumerLockfileSha256 .* not the pinned consumer lock/);
    writeFileSync(packagesPath, packages);
    writeRuntimeManifest(dir, manifest);
    assert.ok(verifyRuntimeDir(dir, { pin: active, platform, arch }));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("a stage with an unsupported node version or symlink is refused", () => {
  const old = makeStage({ nodeVersion: "22.22.1" });
  try {
    assert.throws(() => verifyRuntimeDir(old.dir, { pin: active }), /does not satisfy the upstream engines range/);
  } finally {
    rmSync(old.dir, { recursive: true, force: true });
  }
  if (process.platform !== "win32") {
    const { dir } = makeStage();
    try {
      symlinkSync("/etc/hosts", join(dir, "app", "escape"));
      assert.throws(() => verifyRuntimeDir(dir, { pin: active }), /symlink|symbolic link|unlisted/);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  }
});

test("upstream tags and master are summarized and compared with the pin", () => {
  const lines = [
    "22a53e17f6b4c38096bfa655da76c46f2f9887b3\trefs/tags/dsh-v0.3.0-rc.4",
    "181d6850adc0aee018af2e4d66def7f42f23e3be\trefs/tags/dsh-v0.3.0-rc.3",
    "3c8592f5417a5cb74e52832ac656260f3a3b58ee\trefs/tags/dsh-v0.3.0-rc.2",
    "bb6cdc38265d7e445b9ae6e18ff025cc918a9b87\trefs/tags/dsh-v0.3.0-rc.1",
    "5cbf6b8d614020bb10f4c1343b0f26c61a40767f\trefs/heads/master",
    "d98f5d68519215da48f3002da2cb9c9d2068d81d\trefs/tags/dsh-v0.2.3-alpha.1^{}",
  ];
  const upstream = summarizeUpstream(lines);
  assert.equal(upstream.latest.tag, "dsh-v0.3.0-rc.4");
  assert.equal(upstream.master, "5cbf6b8d614020bb10f4c1343b0f26c61a40767f");
  const current = comparePin(active, upstream);
  assert.equal(current.status.tagMatchesLatest, true);
  assert.equal(current.status.masterAhead, true);
  assert.equal(current.status.newerStableRelease, null);

  const stableLines = [
    ...lines,
    "1111111111111111111111111111111111111111\trefs/tags/dsh-v0.4.0",
  ];
  const stable = summarizeUpstream(stableLines);
  assert.equal(stable.latest.tag, "dsh-v0.4.0");
  const report = comparePin(active, stable);
  assert.equal(report.status.newerStableRelease, "dsh-v0.4.0");
  assert.equal(report.status.productionReady, false);
});

test("the stage writer never lists its own manifest files", () => {
  const { dir } = makeStage();
  try {
    const manifest = readFileSync(join(dir, "runtime.files.sha256"), "utf8");
    assert.ok(!manifest.includes("runtime.json"));
    assert.ok(!manifest.includes("runtime.files.sha256"));
    const runtime = JSON.parse(readFileSync(join(dir, "runtime.json"), "utf8"));
    assert.equal(runtime.schemaVersion, RUNTIME_SCHEMA);
    assert.equal(runtime.filesDigest, sha256Bytes(Buffer.from(manifest, "utf8")));
    assert.equal(sha256Bytes(Buffer.from(manifest, "utf8")), runtime.filesDigest);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
