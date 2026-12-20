// Shared SBOM license inspection helpers for installed npm packages.
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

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

/**
 * The SPDX license a LICENSE/COPYING text proves, or null when the text is not one of the
 * conservative, unambiguous templates below. Detection is deliberately narrow: a missing
 * manifest license stays unknown unless the license text itself names a standard license;
 * the license name is never guessed from a copyright line or a package name.
 */
export function licenseFromText(text) {
  const flat = typeof text === "string" ? text.replace(/\s+/g, " ").trim() : "";
  if (!flat) return null;
  if (/The MIT License/i.test(flat) && /Permission is hereby granted, free of charge/i.test(flat) && /THE SOFTWARE IS PROVIDED "AS IS"/i.test(flat)) return "MIT";
  if (/Apache License/i.test(flat) && /Version 2\.0/i.test(flat)) return "Apache-2.0";
  if (/Permission to use, copy, modify, and\/or distribute this software/i.test(flat)) return "ISC";
  return null;
}

const LICENSE_FILE = /^(licen[cs]e|copying)(\.(md|txt))?$/i;

/** A package's license file, when one exists and its text proves a standard license. */
export function licenseFromLicenseFile(packageDir) {
  if (!existsSync(packageDir)) return null;
  let names;
  try {
    names = readdirSync(packageDir).filter((name) => LICENSE_FILE.test(name)).sort((left, right) => left.localeCompare(right));
  } catch {
    return null;
  }
  for (const name of names) {
    let text;
    try {
      text = readFileSync(join(packageDir, name), "utf8");
    } catch {
      continue;
    }
    const license = licenseFromText(text);
    if (license) return { license, source: name };
  }
  return null;
}

/**
 * The license of one installed package: its package.json license field first, then an
 * unambiguous LICENSE file. A manifest name/version mismatch is not evidence for this lock
 * entry and returns null; nothing is inferred from a directory name or a sibling package.
 */
export function installedLicense(modulesDir, name, version) {
  const packageDir = join(modulesDir, ...name.split("/"));
  const manifestPath = join(packageDir, "package.json");
  if (!existsSync(manifestPath)) return null;
  let manifest;
  try {
    manifest = JSON.parse(readFileSync(manifestPath, "utf8"));
  } catch {
    return null;
  }
  if (manifest?.name !== name || manifest?.version !== version) return null;
  const direct = licenseOf(manifest);
  if (direct) return { license: direct, source: "package.json" };
  return licenseFromLicenseFile(packageDir);
}
