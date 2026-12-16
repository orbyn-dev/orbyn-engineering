import assert from "node:assert/strict";
import { test } from "node:test";
import { cargoPackages, inventory, licenseEntries, npmPackages, runtimePackages } from "./release-evidence.mjs";

test("a lockfile's packages are read, workspace members left out", () => {
  const cargo = cargoPackages(`
[[package]]
name = "orbynd"
version = "0.1.0"

[[package]]
name = "serde"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
`);
  assert.deepEqual(cargo.map((entry) => entry.purl), ["pkg:cargo/serde@1.0.0"]);
  const npm = npmPackages(
    JSON.stringify({ packages: { "": { version: "1" }, "node_modules/@a/b": { version: "2.0.0" } } }),
  );
  assert.deepEqual(npm.map((entry) => entry.name), ["@a/b"]);
  assert.equal(npm[0].purl, "pkg:npm/%40a/b@2.0.0");
});

test("an empty source fails instead of reading as clean", () => {
  assert.throws(() => inventory([{ file: "web/package-lock.json", packages: [] }]), /Incomplete/);
  const bom = inventory([{ file: "x", packages: [{ name: "a", version: "1", purl: "pkg:npm/a@1" }] }]);
  assert.equal(bom.components.length, 1);
});

const runtimeDoc = (overrides = {}) => ({
  schemaVersion: 1,
  product: "deepseek-harness",
  upstream: { tag: "dsh-v0.3.0-rc.2", commit: "3c8592f5", version: "0.3.0-rc.2" },
  node: { version: "26.13.1", license: "MIT" },
  closure: { packages: 1, localPackages: 1 },
  count: 2,
  localCount: 1,
  packages: [
    { name: "@deepseek-ai/dsh", version: "0.3.0-rc.2", license: "MIT", local: true },
    { name: "odd-license", version: "1.0.0", license: "SEE LICENSE IN LICENSE", local: false },
  ],
  ...overrides,
});

test("the DeepSeek runtime package list becomes npm components plus the bundled Node", () => {
  const runtime = runtimePackages(JSON.stringify(runtimeDoc()));
  assert.equal(runtime.count, 2);
  assert.equal(runtime.localCount, 1);
  assert.equal(runtime.packages[0].purl, "pkg:npm/%40deepseek-ai/dsh@0.3.0-rc.2");
  assert.deepEqual(runtime.upstream, { tag: "dsh-v0.3.0-rc.2", commit: "3c8592f5", version: "0.3.0-rc.2" });
  assert.equal(runtime.node.purl, "pkg:generic/node@26.13.1");
  assert.equal(runtime.node.type, "application");

  const bom = inventory([{ file: "runtime-packages.json", packages: [...runtime.packages, runtime.node] }]);
  assert.equal(bom.components.length, 3);
  const node = bom.components.find((component) => component.name === "node");
  assert.equal(node.type, "application");
  assert.deepEqual(node.licenses, [{ expression: "MIT" }]);
  assert.deepEqual(
    bom.components.find((component) => component.name === "odd-license").licenses,
    [{ license: { name: "SEE LICENSE IN LICENSE" } }],
    "a non-SPDX license keeps its name rather than claiming an expression",
  );
});

test("an empty or inconsistent runtime package list fails", () => {
  assert.throws(() => runtimePackages(JSON.stringify(runtimeDoc({ packages: [], count: 0 }))), /Incomplete/);
  assert.throws(() => runtimePackages(JSON.stringify(runtimeDoc({ count: 5 }))), /Incomplete/);
  assert.throws(() => runtimePackages("{}"), /Incomplete/);
  assert.deepEqual(licenseEntries("(MIT OR CC0-1.0)"), [{ expression: "(MIT OR CC0-1.0)" }]);
  assert.equal(licenseEntries("UNLICENSED"), undefined);
});
