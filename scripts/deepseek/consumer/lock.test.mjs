// Tests for the committed consumer dependency locks and the pin's expected hashes.
// Synthetic fixtures plus the repository's real lockfiles; no network and no runtime build.
import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { gzipSync } from "node:zlib";
import {
  CONSUMER_TARGETS,
  consumerLockEntry,
  consumerTarget,
  decodeConsumerLock,
  encodeConsumerLock,
  normalizeConsumerLock,
  readConsumerLock,
  updatePinnedConsumerLock,
  verifyConsumerLocks,
} from "./lock.mjs";
import { readPin, sha256Bytes } from "../lib.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, "../../..");
const PIN_PATH = join(root, "scripts", "deepseek-pin.json");
const { pin, active } = readPin(PIN_PATH);

function tempDir(t) {
  const dir = mkdtempSync(join(tmpdir(), "deepseek-consumer-lock-test-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return dir;
}

const LOCAL = "@deepseek-ai/dsh-app-cast@file:../pack-dsh/deepseek-ai-dsh-app-cast-0.3.0-rc.4.tgz";
const LOCAL_NAME = "resolution: {integrity: sha512-LOCALONLY==, tarball: file:../pack-dsh/deepseek-ai-dsh-app-cast-0.3.0-rc.4.tgz}";
const EXTERNAL_NAME = "resolution: {integrity: sha512-EXTERNAL==, tarball: https://registry.npmjs.org/@aws-sdk/core/-/core-3.982.1.tgz}";
function fixtureLock() {
  return [
    "lockfileVersion: '9.0'",
    "",
    "importers:",
    "  .:",
    "    dependencies:",
    "      '@deepseek-ai/dsh-app-cast':",
    "        specifier: file:../pack-dsh/deepseek-ai-dsh-app-cast-0.3.0-rc.4.tgz",
    "        version: file:../pack-dsh/deepseek-ai-dsh-app-cast-0.3.0-rc.4.tgz",
    "",
    "packages:",
    "  " + LOCAL + ":",
    "    " + LOCAL_NAME,
    "  '@aws-sdk/core@3.982.1':",
    "    " + EXTERNAL_NAME,
    "",
  ].join("\n");
}

test("the repository pins one checked lock per OS for all four targets", () => {
  const report = verifyConsumerLocks(active, { root });
  assert.deepEqual(Object.keys(report.targets).sort(), [...CONSUMER_TARGETS].sort());
  assert.equal(report.files.length, 2);
  assert.equal(report.targets["darwin-arm64"].file, "scripts/deepseek/locks/consumer-darwin.yaml.gz");
  assert.equal(report.targets["darwin-arm64"].sha256, report.targets["darwin-x64"].sha256, "macOS arm64/x64 share the OS-scoped lock");
  assert.equal(report.targets["win32-x64"].sha256, report.targets["win32-arm64"].sha256, "Windows x64/arm64 share the OS-scoped lock");
  assert.notEqual(report.targets["darwin-arm64"].sha256, report.targets["win32-x64"].sha256, "macOS and Windows have different optional/local closures");
  for (const target of CONSUMER_TARGETS) {
    const info = report.targets[target];
    assert.equal(info.bytes > 1_000_000, true);
    assert.equal(info.localTarballs, 385);
    assert.equal(info.externalIntegrities, 712);
    const lock = readConsumerLock(active, target, { root });
    assert.equal(lock.sha256, active.consumerLocks[target].sha256);
    assert.equal(normalizeConsumerLock(lock.text), lock.text, "the committed lock is already normalised");
    assert.match(lock.text, /^lockfileVersion: '9\.0'/m);
    assert.ok(lock.text.includes("@aws-sdk/core@"), "the pinned external AWS SDK graph is in the lock");
    assert.ok(lock.text.includes("@smithy/core@"), "the pinned external smithy graph is in the lock");
  }
  assert.equal(consumerTarget("darwin", "arm64"), "darwin-arm64");
  assert.equal(consumerTarget("win32", "x64"), "win32-x64");
});

test("normalisation strips only local-tarball integrities", () => {
  const full = fixtureLock();
  const normalized = normalizeConsumerLock(full);
  assert.equal(normalized.includes("sha512-LOCALONLY"), false, "local tarball integrity is removed");
  assert.equal(normalized.includes("tarball: file:../pack-dsh/deepseek-ai-dsh-app-cast-0.3.0-rc.4.tgz}"), true);
  assert.equal(normalized.includes("integrity: sha512-EXTERNAL=="), true, "external integrity is kept");
  assert.equal(normalizeConsumerLock(normalized), normalized, "normalisation is idempotent");
  assert.throws(() => normalizeConsumerLock(normalized.replace("lockfileVersion: '9.0'", "lockfileVersion: '8.0'")), /lockfileVersion 9\.0/);
  assert.throws(() => normalizeConsumerLock(normalized + "  '/x':\n    resolution: {tarball: file:/Users/someone/build/x.tgz}\n"), /absolute build path|non-portable file:/);
  assert.throws(() => normalizeConsumerLock(full.replace("pack-dsh", "somewhere")), /non-portable file:/);
  assert.throws(() => normalizeConsumerLock(""), /empty/);
});

test("encoding is deterministic and round-trips", () => {
  const first = encodeConsumerLock(fixtureLock());
  const second = encodeConsumerLock(fixtureLock());
  assert.deepEqual(first, second);
  assert.equal(first.subarray(0, 10).toString("hex"), "1f8b0800000000000203");
  assert.equal(decodeConsumerLock(first), normalizeConsumerLock(fixtureLock()));
});

test("a lock that is missing, unnormalised or differs from the pin is refused", (t) => {
  const tampered = JSON.parse(JSON.stringify(active));
  tampered.consumerLocks["darwin-arm64"].sha256 = "0".repeat(64);
  assert.throws(() => readConsumerLock(tampered, "darwin-arm64", { root }), /is .* not the pinned/);
  delete tampered.consumerLocks["win32-arm64"];
  assert.throws(() => readConsumerLock(tampered, "win32-arm64", { root }), /no consumer lock is pinned/);
  assert.throws(() => consumerLockEntry(tampered, "linux-x64"), /no consumer lock is pinned/);
  const missing = JSON.parse(JSON.stringify(active));
  missing.consumerLocks["darwin-arm64"].file = "scripts/deepseek/locks/missing.yaml.gz";
  assert.throws(() => readConsumerLock(missing, "darwin-arm64", { root }), /is missing/);
  // A committed full lock (with local integrities) is rejected as not normalised.
  const temp = tempDir(t);
  mkdirSync(join(temp, "scripts", "deepseek", "locks"), { recursive: true });
  const full = fixtureLock();
  writeFileSync(join(temp, "scripts", "deepseek", "locks", "consumer-darwin.yaml.gz"), encodeRawGzip(full));
  const fullPin = JSON.parse(JSON.stringify(active));
  fullPin.consumerLocks["darwin-arm64"] = { file: "scripts/deepseek/locks/consumer-darwin.yaml.gz", sha256: sha256Bytes(Buffer.from(full, "utf8")) };
  assert.throws(() => readConsumerLock(fullPin, "darwin-arm64", { root: temp }), /not normalised/);
});

function encodeRawGzip(text) {
  // gzip without normalisation, to exercise the not-normalised refusal.
  return gzipSync(Buffer.from(text, "utf8"));
}

test("updating a lock rewrites the shared file and both targets' pin hashes", (t) => {
  const temp = tempDir(t);
  const pinPath = join(temp, "scripts", "deepseek-pin.json");
  mkdirSync(dirname(pinPath), { recursive: true });
  writeFileSync(pinPath, JSON.stringify(pin, null, 2) + "\n");
  const text = normalizeConsumerLock(fixtureLock());
  const result = updatePinnedConsumerLock(pinPath, "darwin-arm64", text, { root: temp });
  assert.equal(result.file, "scripts/deepseek/locks/consumer-darwin.yaml.gz");
  assert.equal(result.sha256, sha256Bytes(Buffer.from(text, "utf8")));
  assert.equal(existsSync(join(temp, "scripts", "deepseek", "locks", "consumer-darwin.yaml.gz")), true);
  const updated = readPin(pinPath).active;
  assert.equal(updated.consumerLocks["darwin-arm64"].sha256, result.sha256);
  assert.equal(updated.consumerLocks["darwin-x64"].sha256, result.sha256, "both macOS targets move together");
  assert.notEqual(updated.consumerLocks["win32-x64"].sha256, result.sha256, "the other OS is untouched");
  assert.equal(readConsumerLock(updated, "darwin-x64", { root: temp }).sha256, result.sha256);
});
