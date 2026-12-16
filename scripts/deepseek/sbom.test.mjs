import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { PACKAGES_FILE, installedPackages, licenseOf, runtimePackagesDoc } from "./sbom.mjs";

const writePackage = (dir, manifest) => {
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, "package.json"), JSON.stringify(manifest));
};

test("the installed tree becomes a pointed package list with local closure flags", () => {
  const modules = mkdtempSync(join(tmpdir(), "orbyn-dsh-sbom-"));
  try {
    writePackage(join(modules, "@deepseek-ai", "dsh"), { name: "@deepseek-ai/dsh", version: "0.3.0-rc.2", license: "MIT" });
    writePackage(join(modules, "nested"), { name: "nested", version: "1.0.0" });
    writePackage(join(modules, "nested", "node_modules", "dep"), { name: "dep", version: "2.0.0", license: { type: "Apache-2.0" } });
    writePackage(join(modules, "left-pad"), { name: "left-pad", version: "1.3.0", license: "WTFPL" });
    const packages = installedPackages(modules);
    assert.deepEqual(packages.map((pkg) => pkg.name).sort(), ["@deepseek-ai/dsh", "dep", "left-pad", "nested"]);
    assert.deepEqual(
      packages.map((pkg) => [pkg.name, pkg.license]).sort(),
      [
        ["@deepseek-ai/dsh", "MIT"],
        ["dep", "Apache-2.0"],
        ["left-pad", "WTFPL"],
        ["nested", null],
      ],
    );

    const active = { tag: "dsh-v0.3.0-rc.2", commit: "3c8592f5", version: "0.3.0-rc.2" };
    const doc = runtimePackagesDoc({
      active,
      nodeVersion: "26.13.1",
      packages,
      closure: [{ name: "@deepseek-ai/dsh", version: "0.3.0-rc.2" }],
      lockfileSha256: "abc",
    });
    assert.equal(PACKAGES_FILE, "runtime-packages.json");
    assert.equal(doc.schemaVersion, 1);
    assert.equal(doc.count, 4);
    assert.equal(doc.localCount, 1);
    assert.equal(doc.closure.localPackages, 1);
    assert.equal(doc.closure.consumerLockfileSha256, "abc");
    assert.equal(doc.node.version, "26.13.1");
    assert.equal(doc.packages.find((pkg) => pkg.name === "@deepseek-ai/dsh").local, true);
    assert.equal(doc.packages.find((pkg) => pkg.name === "dep").local, false);
    assert.equal(doc.packages.find((pkg) => pkg.name === "nested").license, null);

    assert.throws(
      () => runtimePackagesDoc({ active, nodeVersion: "26.13.1", packages, closure: [{ name: "@deepseek-ai/dsh", version: "9.9.9" }] }),
      /incomplete/,
      "a closure package missing from the installed tree fails the build",
    );
  } finally {
    rmSync(modules, { recursive: true, force: true });
  }
});

test("license forms are read from string, object and list manifests", () => {
  assert.equal(licenseOf({ license: " MIT " }), "MIT");
  assert.equal(licenseOf({ license: { type: "ISC" } }), "ISC");
  assert.equal(licenseOf({ licenses: [{ type: "MIT" }, { type: "Apache-2.0" }] }), "MIT OR Apache-2.0");
  assert.equal(licenseOf({}), null);
  assert.equal(licenseOf({ license: "" }), null);
});
