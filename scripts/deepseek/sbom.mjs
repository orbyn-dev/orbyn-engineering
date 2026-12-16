// The runtime's installed package inventory, the source of its CycloneDX SBOM.
// It lists every package in the shipped node_modules tree (local workspace closure
// plus registry-resolved dependencies), with its license and whether it came from
// the pinned upstream checkout. The build writes runtime-packages.json into the
// stage; release-evidence.mjs turns it into CycloneDX components and release
// checks validate it against the manifest.

import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

export const PACKAGES_FILE = "runtime-packages.json";

/** The license a package manifests: an SPDX string, an object type, or a list joined with OR. */
export function licenseOf(manifest) {
  if (typeof manifest.license === "string") return manifest.license.trim() || null;
  if (manifest.license && typeof manifest.license.type === "string") return manifest.license.type.trim() || null;
  if (Array.isArray(manifest.licenses)) {
    const types = manifest.licenses.map((entry) => (typeof entry === "string" ? entry : entry?.type)).filter((entry) => typeof entry === "string" && entry.trim() !== "");
    return types.length > 0 ? types.join(" OR ") : null;
  }
  return null;
}

/** Every package installed under one node_modules tree, including nested trees. */
export function installedPackages(modulesDir) {
  if (!existsSync(modulesDir)) throw new Error("No node_modules at " + modulesDir + ".");
  const found = new Map();
  const collect = (packageDir, depth) => {
    const manifestPath = join(packageDir, "package.json");
    if (!existsSync(manifestPath)) return;
    const manifest = JSON.parse(readFileSync(manifestPath, "utf8"));
    if (typeof manifest.name !== "string" || typeof manifest.version !== "string") {
      throw new Error(packageDir + "/package.json has no name/version.");
    }
    const key = manifest.name + "@" + manifest.version;
    if (!found.has(key)) found.set(key, { name: manifest.name, version: manifest.version, license: licenseOf(manifest) });
    const nested = join(packageDir, "node_modules");
    if (existsSync(nested)) walk(nested, depth + 1);
  };
  const walk = (dir, depth) => {
    if (depth > 8) throw new Error("The installed tree nests deeper than expected at " + dir + ".");
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      if (!entry.isDirectory() || entry.name === ".bin") continue;
      const full = join(dir, entry.name);
      if (entry.name.startsWith("@")) {
        for (const child of readdirSync(full, { withFileTypes: true })) {
          if (child.isDirectory()) collect(join(full, child.name), depth);
        }
      } else {
        collect(full, depth);
      }
    }
  };
  walk(modulesDir, 0);
  return [...found.values()].sort((left, right) => left.name.localeCompare(right.name) || left.version.localeCompare(right.version));
}

/** The runtime-packages.json document for a staged tree. */
export function runtimePackagesDoc({ active, nodeVersion, packages, closure, lockfileSha256 }) {
  const local = new Map(closure.map((entry) => [entry.name, entry.version ?? entry.manifest?.version]));
  const rows = packages.map((pkg) => {
    if (!pkg.name || !pkg.version) throw new Error("A package in the installed tree has no name or version.");
    return { name: pkg.name, version: pkg.version, license: pkg.license ?? null, local: local.get(pkg.name) === pkg.version };
  });
  const localCount = rows.filter((row) => row.local).length;
  if (localCount !== local.size) {
    throw new Error("The installed tree holds " + localCount + " of the " + local.size + " packed closure packages; the runtime is incomplete.");
  }
  return {
    schemaVersion: 1,
    product: "deepseek-harness",
    upstream: { tag: active.tag, commit: active.commit, version: active.version },
    node: { version: nodeVersion, license: "MIT" },
    closure: { packages: local.size, localPackages: localCount, consumerLockfileSha256: lockfileSha256 ?? null },
    count: rows.length,
    localCount,
    packages: rows,
  };
}
