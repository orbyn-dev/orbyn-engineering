import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test, { after } from "node:test";
import { NODE_SEA_FUSE, countSentinel, engineHostChoice, hostNodeProblem } from "./node-host-check.mjs";

const wrongMajor =
  "Orbyn builds the engine host with Node 22; this is Node 26.13.1. Install Node 22 from nodejs.org and run again, or set ORBYN_NO_ENGINE_HOST=1 to build without the engine host.";
const wrongBinary =
  "This Node cannot build the engine host (Homebrew's Node, for one, cannot). Install Node 22 from nodejs.org and run again, or set ORBYN_NO_ENGINE_HOST=1 to build without the engine host.";
const devOptOut =
  "Engine host is off for this dev run (ORBYN_NO_ENGINE_HOST=1): the app uses the Rust drivers only.";
const nonDevOptOut =
  "ORBYN_NO_ENGINE_HOST only applies to npm run dev; a release build always includes the engine host.";

const binaryWith = (count) =>
  Buffer.from(`leading bytes ${`${NODE_SEA_FUSE} between bytes `.repeat(count)}trailing bytes`);

test("Node 22 with one sentinel can build the engine host", () => {
  assert.equal(hostNodeProblem({ version: "22.23.5", executableBytes: binaryWith(1) }), null);
});

test("Node 26 is rejected for the wrong major", () => {
  assert.equal(hostNodeProblem({ version: "26.13.1", executableBytes: binaryWith(1) }), wrongMajor);
});

test("Node 22 with no sentinel is rejected", () => {
  assert.equal(hostNodeProblem({ version: "22.23.5", executableBytes: binaryWith(0) }), wrongBinary);
});

test("Node 22 with two sentinels is rejected", () => {
  assert.equal(hostNodeProblem({ version: "22.14.0", executableBytes: binaryWith(2) }), wrongBinary);
});

test("rejection sentences are the exact one-line messages", () => {
  for (const sentence of [wrongMajor, wrongBinary]) {
    assert.match(sentence, /\.$/);
    assert.doesNotMatch(sentence, /\n/);
  }
});

test("a precomputed sentinel count works too", () => {
  assert.equal(hostNodeProblem({ version: "22.23.5", fuseCount: 1 }), null);
  assert.equal(hostNodeProblem({ version: "22.23.5", fuseCount: 0 }), wrongBinary);
});

test("dev with the opt-out skips the engine host", () => {
  assert.deepEqual(engineHostChoice({ dev: true, optOut: true }), { skip: true, note: devOptOut });
});

test("the opt-out without dev is refused with a warning", () => {
  assert.deepEqual(engineHostChoice({ dev: false, optOut: true }), { skip: false, note: nonDevOptOut });
});

test("dev without the opt-out builds the engine host", () => {
  assert.deepEqual(engineHostChoice({ dev: true, optOut: false }), { skip: false, note: null });
});

test("neither dev nor the opt-out builds the engine host", () => {
  assert.deepEqual(engineHostChoice({ dev: false, optOut: false }), { skip: false, note: null });
});

// Fixture binaries on disk, not only buffers: the real check reads process.execPath, and a sentinel that
// straddles a read boundary or sits at EOF must still count.
const FUSE_BYTES = Buffer.from(NODE_SEA_FUSE);
const fixtures = mkdtempSync(join(tmpdir(), "orbyn-node-host-check-"));
after(() => rmSync(fixtures, { recursive: true, force: true }));

function fixture(name, bytes) {
  const path = join(fixtures, name);
  writeFileSync(path, bytes);
  return path;
}

const CHUNK = 4096;
const filler = (size) => Buffer.alloc(size, 0x61);
const sentinelAt = (bytes, offset) => {
  FUSE_BYTES.copy(bytes, offset);
  return bytes;
};

const absent = fixture("no-sentinel.bin", filler(CHUNK));
const straddling = fixture("sentinel-straddling-4096.bin", sentinelAt(filler(CHUNK * 2), CHUNK - 10));
const atEnd = fixture("sentinel-at-end.bin", sentinelAt(filler(CHUNK), CHUNK - FUSE_BYTES.length));
const twice = fixture(
  "two-sentinels.bin",
  sentinelAt(sentinelAt(filler(CHUNK * 2), CHUNK - 10), CHUNK * 2 - FUSE_BYTES.length),
);

test("a fixture binary with no sentinel is rejected", () => {
  const bytes = readFileSync(absent);
  assert.equal(countSentinel(bytes), 0);
  assert.equal(hostNodeProblem({ version: "22.0.0", executableBytes: bytes }), wrongBinary);
});

test("a fixture binary with one sentinel straddling a 4096-byte boundary is accepted", () => {
  const bytes = readFileSync(straddling);
  const index = bytes.indexOf(FUSE_BYTES);
  assert.equal(index, CHUNK - 10);
  assert.ok(index + FUSE_BYTES.length > CHUNK, "the sentinel must cross the boundary");
  assert.equal(countSentinel(bytes), 1);
  assert.equal(hostNodeProblem({ version: "22.0.0", executableBytes: bytes }), null);
});

test("a fixture binary with one sentinel at the very end is accepted", () => {
  const bytes = readFileSync(atEnd);
  assert.ok(bytes.subarray(-FUSE_BYTES.length).equals(FUSE_BYTES), "the sentinel must end the file");
  assert.equal(countSentinel(bytes), 1);
  assert.equal(hostNodeProblem({ version: "22.0.0", executableBytes: bytes }), null);
});

test("a fixture binary with two sentinels is rejected", () => {
  const bytes = readFileSync(twice);
  assert.equal(countSentinel(bytes), 2);
  assert.equal(hostNodeProblem({ version: "22.0.0", executableBytes: bytes }), wrongBinary);
});
