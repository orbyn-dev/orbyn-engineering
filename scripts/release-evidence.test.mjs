import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { gzipSync } from "node:zlib";
import { cargoLicenseIndex, cargoPackages, crateManifestText, inventory, licenseEntries, npmPackages } from "./release-evidence.mjs";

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

test("a non-SPDX license keeps its name rather than claiming an expression", () => {
  const bom = inventory([{ file: "x", packages: [{ name: "odd-license", version: "1.0.0", purl: "pkg:npm/odd-license@1.0.0", license: "SEE LICENSE IN LICENSE" }] }]);
  assert.deepEqual(
    bom.components[0].licenses,
    [{ license: { name: "SEE LICENSE IN LICENSE" } }],
  );
  assert.deepEqual(licenseEntries("(MIT OR CC0-1.0)"), [{ expression: "(MIT OR CC0-1.0)" }]);
  assert.equal(licenseEntries("UNLICENSED"), undefined);
});
const writeText = (file, text) => {
  mkdirSync(join(file, ".."), { recursive: true });
  writeFileSync(file, text);
};

const tarEntry = (name, content) => {
  const header = Buffer.alloc(512, 0);
  header.write(name, 0, 100, "utf8");
  header.write("0000644\0", 100, 8, "ascii");
  header.write("0000000\0", 108, 8, "ascii");
  header.write("0000000\0", 116, 8, "ascii");
  header.write((content.length).toString(8).padStart(11, "0") + "\0", 124, 12, "ascii");
  header.write("00000000000\0", 136, 12, "ascii");
  header.fill(" ", 148, 156);
  header[156] = "0".charCodeAt(0);
  header.write("ustar\0", 257, 6, "ascii");
  header.write("00", 263, 2, "ascii");
  let sum = 0;
  for (const byte of header) sum += byte;
  header.write(sum.toString(8).padStart(6, "0") + "\0 ", 148, 8, "ascii");
  const body = Buffer.from(content, "utf8");
  return Buffer.concat([header, body, Buffer.alloc((512 - (body.length % 512)) % 512, 0)]);
};

const crate = (name, version, manifest) =>
  gzipSync(Buffer.concat([tarEntry(`${name}-${version}/Cargo.toml`, manifest), Buffer.alloc(1024, 0)]));

test("npm lock licenses, installed manifests and LICENSE files are recorded with their source", () => {
  const modules = mkdtempSync(join(tmpdir(), "orbyn-evidence-npm-"));
  try {
    writeText(join(modules, "@a", "b", "package.json"), JSON.stringify({ name: "@a/b", version: "2.0.0", license: "MIT" }));
    writeText(join(modules, "file-only", "package.json"), JSON.stringify({ name: "file-only", version: "3.0.0" }));
    writeText(join(modules, "file-only", "LICENSE"), "The MIT License (MIT)\n\nPermission is hereby granted, free of charge, to any person obtaining a copy.\n\nTHE SOFTWARE IS PROVIDED \"AS IS\".\n");
    writeText(join(modules, "no-license", "package.json"), JSON.stringify({ name: "no-license", version: "4.0.0" }));
    const lock = {
      packages: {
        "": { version: "1" },
        "node_modules/lock-licensed": { version: "1.0.0", license: "Apache-2.0" },
        "node_modules/@a/b": { version: "2.0.0" },
        "node_modules/file-only": { version: "3.0.0" },
        "node_modules/no-license": { version: "4.0.0" },
        "node_modules/not-installed": { version: "5.0.0" },
      },
    };
    const npm = npmPackages(JSON.stringify(lock), { modulesDir: modules, installedPrefix: "web/node_modules" });
    const by = Object.fromEntries(npm.map((entry) => [entry.name, entry]));
    assert.deepEqual([by["lock-licensed"].license, by["lock-licensed"].licenseSource], ["Apache-2.0", "web/package-lock.json#node_modules/lock-licensed"]);
    assert.deepEqual([by["@a/b"].license, by["@a/b"].licenseSource], ["MIT", "web/node_modules/@a/b/package.json"]);
    assert.deepEqual([by["file-only"].license, by["file-only"].licenseSource], ["MIT", "web/node_modules/file-only/LICENSE"]);
    assert.equal(by["no-license"].license, null);
    assert.equal(by["no-license"].licenseSource, null);
    assert.equal(by["not-installed"].license, null, "a lock entry with no license and no installed package stays unknown");
    assert.equal(by["not-installed"].licenseSource, null);
  } finally {
    rmSync(modules, { recursive: true, force: true });
  }
});

test("Cargo crate licenses resolve from local manifests and cached crates only, never a guess", () => {
  const home = mkdtempSync(join(tmpdir(), "orbyn-evidence-cargo-"));
  try {
    writeText(join(home, "registry", "src", "index.test", "alpha-1.2.3", "Cargo.toml"), "[package]\nname = \"alpha\"\nversion = \"1.2.3\"\nlicense = \"MIT\"\n");
    writeText(join(home, "git", "checkouts", "orbyn-engine-test", "rev", "Cargo.toml"), "[workspace]\nmembers = [\"crates/*\"]\n[workspace.package]\nversion = \"0.2.0\"\n");
    writeText(join(home, "git", "checkouts", "orbyn-engine-test", "rev", "crates", "beta", "Cargo.toml"), "[package]\nname = \"beta\"\nversion.workspace = true\nlicense = \"Apache-2.0\"\n");
    writeText(join(home, "registry", "cache", "index.test", "gamma-4.5.6.crate"), crate("gamma", "4.5.6", "[package]\nname = \"gamma\"\nversion = \"4.5.6\"\nlicense = \"ISC\"\n"));
    writeText(join(home, "registry", "src", "index.test", "no-license-1.0.0", "Cargo.toml"), "[package]\nname = \"no-license\"\nversion = \"1.0.0\"\n");
    const wanted = new Set(["alpha@1.2.3", "beta@0.2.0", "gamma@4.5.6", "delta@9.9.9", "no-license@1.0.0"]);
    const index = cargoLicenseIndex({ cargoHome: home, wanted });
    assert.deepEqual(index.get("alpha@1.2.3"), { license: "MIT", source: "cargo-registry:alpha-1.2.3/Cargo.toml" });
    assert.deepEqual(index.get("beta@0.2.0"), { license: "Apache-2.0", source: "cargo-git:beta-0.2.0/Cargo.toml" });
    assert.deepEqual(index.get("gamma@4.5.6"), { license: "ISC", source: "cargo-cache:gamma-4.5.6.crate/Cargo.toml" });
    assert.equal(index.has("delta@9.9.9"), false, "a crate with no local manifest or cached archive stays unknown");
    assert.equal(index.has("no-license@1.0.0"), false, "a manifest without a license field is not filled in");
    for (const evidence of index.values()) assert.ok(!evidence.source.includes(home), "sources never carry an absolute path");
    assert.deepEqual(cargoLicenseIndex({ cargoHome: home, wanted }), index, "the index is deterministic");
    assert.equal(crateManifestText(join(home, "registry", "cache", "index.test", "gamma-4.5.6.crate"), "gamma", "4.5.6")?.includes("ISC"), true);
    const lock = `[[package]]\nname = \"alpha\"\nversion = \"1.2.3\"\nsource = \"registry+https://example.test\"\n\n[[package]]\nname = \"delta\"\nversion = \"9.9.9\"\nsource = \"registry+https://example.test\"\n`;
    const packages = cargoPackages(lock, { licenses: index });
    assert.deepEqual(packages.map((entry) => [entry.name, entry.license, entry.licenseSource]), [
      ["alpha", "MIT", "cargo-registry:alpha-1.2.3/Cargo.toml"],
      ["delta", null, null],
    ]);
    const bom = inventory([{ file: "Cargo.lock", packages }]);
    assert.deepEqual(bom.components[0].properties, [{ name: "orbyn:license-source", value: "cargo-registry:alpha-1.2.3/Cargo.toml" }]);
    assert.equal(bom.components[1].licenses, undefined);
    assert.equal(bom.components[1].properties, undefined);
  } finally {
    rmSync(home, { recursive: true, force: true });
  }
});

test("the same inputs produce byte-identical inventory with license sources", () => {
  const sources = [{
    file: "x",
    packages: [
      { name: "b", version: "1", purl: "pkg:npm/b@1", license: "MIT", licenseSource: "web/package-lock.json#node_modules/b" },
      { name: "a", version: "1", purl: "pkg:npm/a@1", license: null, licenseSource: null },
    ],
  }];
  const first = JSON.stringify(inventory(sources));
  assert.equal(first, JSON.stringify(inventory(sources)));
  const bom = inventory(sources);
  assert.equal(bom.components[0].name, "a");
  assert.equal(bom.components[1].properties[0].value, "web/package-lock.json#node_modules/b");
});
