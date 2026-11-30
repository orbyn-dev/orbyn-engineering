import assert from "node:assert/strict";
import test from "node:test";
import { NODE_SEA_FUSE, hostNodeProblem } from "./node-host-check.mjs";

const wrongMajor =
  "Orbyn builds the engine host with Node 22; this is Node 26.13.1. Install Node 22 from nodejs.org and run again, or set ORBYN_NO_ENGINE_HOST=1 to build without the engine host.";
const wrongBinary =
  "This Node cannot build the engine host (Homebrew's Node, for one, cannot). Install Node 22 from nodejs.org and run again, or set ORBYN_NO_ENGINE_HOST=1 to build without the engine host.";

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
