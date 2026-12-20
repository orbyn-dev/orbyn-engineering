import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { installedLicense, licenseFromLicenseFile, licenseFromText, licenseOf } from "./sbom.mjs";

const writePackage = (dir, manifest) => {
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, "package.json"), JSON.stringify(manifest));
};

test("license forms are read from string, object and list manifests", () => {
  assert.equal(licenseOf({ license: " MIT " }), "MIT");
  assert.equal(licenseOf({ license: { type: "ISC" } }), "ISC");
  assert.equal(licenseOf({ licenses: [{ type: "MIT" }, { type: "Apache-2.0" }] }), "MIT OR Apache-2.0");
  assert.equal(licenseOf({}), null);
  assert.equal(licenseOf({ license: "" }), null);
});

test("an installed package license comes from its manifest, then an unambiguous LICENSE file", () => {
  const modules = mkdtempSync(join(tmpdir(), "orbyn-license-"));
  try {
    writePackage(join(modules, "@scope", "manifest"), { name: "@scope/manifest", version: "1.0.0", license: "MIT" });
    writePackage(join(modules, "object-license"), { name: "object-license", version: "2.0.0", license: { type: "ISC" } });
    writePackage(join(modules, "file-license"), { name: "file-license", version: "3.0.0" });
    writeFileSync(join(modules, "file-license", "license"), "The MIT License (MIT)\n\nCopyright (c) 2024 Example\n\nPermission is hereby granted, free of charge, to any person obtaining a copy of this software\n\nTHE SOFTWARE IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF ANY KIND.\n");
    writePackage(join(modules, "weak"), { name: "weak", version: "4.0.0" });
    writeFileSync(join(modules, "weak", "LICENSE"), "Copyright 2024 Example. All rights reserved.\n");
    writePackage(join(modules, "no-license"), { name: "no-license", version: "5.0.0" });

    assert.deepEqual(installedLicense(modules, "@scope/manifest", "1.0.0"), { license: "MIT", source: "package.json" });
    assert.deepEqual(installedLicense(modules, "object-license", "2.0.0"), { license: "ISC", source: "package.json" });
    assert.deepEqual(installedLicense(modules, "file-license", "3.0.0"), { license: "MIT", source: "license" });
    assert.equal(installedLicense(modules, "weak", "4.0.0"), null, "a copyright line alone is not a license");
    assert.equal(installedLicense(modules, "no-license", "5.0.0"), null);
    assert.equal(installedLicense(modules, "@scope/manifest", "9.9.9"), null, "a different installed version is not evidence");
    assert.equal(installedLicense(modules, "missing", "1.0.0"), null);

    assert.equal(licenseFromText("MIT License\n\nCopyright 2024 Example"), null, "a name plus copyright is not enough");
    assert.equal(licenseFromText("Apache License, Version 2.0\n\nLicensed under the Apache License, Version 2.0"), "Apache-2.0");
    assert.equal(licenseFromText("Permission to use, copy, modify, and/or distribute this software for any purpose is hereby granted."), "ISC");
    assert.equal(licenseFromLicenseFile(join(modules, "weak")), null);
  } finally {
    rmSync(modules, { recursive: true, force: true });
  }
});
