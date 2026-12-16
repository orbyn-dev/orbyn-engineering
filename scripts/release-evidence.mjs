// Writes what a release must carry beside its files: a SHA-256 for each asset and a
// CycloneDX inventory from the lockfiles and, when the package carries one, the
// bundled DeepSeek runtime's installed package list. A release with nothing to list
// fails: an empty scan is an incomplete one, never a clean one.
// Usage: node scripts/release-evidence.mjs <out-dir> <asset>...
import { createHash } from "node:crypto";
import { copyFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const RUNTIME_PACKAGES = join("build", "deepseek", "runtime-packages.json");
const RUNTIME_MANIFEST = join("build", "deepseek", "SOURCE_MANIFEST.json");
const NPM_SCOPE = "@";

function npmPurl(name, version) {
  return "pkg:npm/" + name.replace(NPM_SCOPE, "%40") + "@" + version;
}

/** `[[package]]` entries from a Cargo.lock. */
export function cargoPackages(text) {
  return text
    .split("[[package]]")
    .slice(1)
    .map((block) => ({
      name: /^name = "(.+)"$/m.exec(block)?.[1],
      version: /^version = "(.+)"$/m.exec(block)?.[1],
      external: /^source = /m.test(block),
    }))
    .filter((entry) => entry.name && entry.version && entry.external)
    .map(({ name, version }) => ({ name, version, purl: `pkg:cargo/${name}@${version}` }));
}

/** Installed packages from an npm lockfile, version 2 or later. */
export function npmPackages(text) {
  return Object.entries(JSON.parse(text).packages ?? {})
    .filter(([path, entry]) => path.includes("node_modules/") && entry.version && !entry.link)
    .map(([path, entry]) => {
      const name = path.slice(path.lastIndexOf("node_modules/") + "node_modules/".length);
      return { name, version: entry.version, purl: npmPurl(name, entry.version) };
    });
}

/** CycloneDX license entries for one manifest license string: an SPDX expression when it is one, a name otherwise. */
export function licenseEntries(license) {
  const text = typeof license === "string" ? license.trim() : "";
  if (!text || /^(UNLICENSED|PROPRIETARY)/i.test(text)) return undefined;
  // An SPDX expression is one id, or ids joined by AND/OR/WITH; a plain sentence ("SEE LICENSE IN LICENSE") is a name.
  const spdxChars = /^[A-Za-z0-9.+\-() ]+$/.test(text);
  const single = !text.replace(/[()]/g, " ").trim().includes(" ");
  if (spdxChars && (single || /\b(AND|OR|WITH)\b/.test(text))) return [{ expression: text }];
  return [{ license: { name: text } }];
}

/**
 * The components of a staged runtime's runtime-packages.json (written by
 * scripts/deepseek/build-runtime.mjs): every installed package plus the bundled Node.
 * @param {string} text the JSON text
 */
export function runtimePackages(text) {
  const doc = JSON.parse(text);
  if (!doc || doc.schemaVersion !== 1 || doc.product !== "deepseek-harness" || !Array.isArray(doc.packages)) {
    throw new Error("Incomplete: the DeepSeek runtime package list is not a schema 1 inventory.");
  }
  if (doc.packages.length === 0 || doc.packages.length !== doc.count) {
    throw new Error("Incomplete: the DeepSeek runtime package list has " + doc.packages.length + " entries but says " + doc.count + ".");
  }
  if (typeof doc.node?.version !== "string" || doc.node.version.trim() === "") {
    throw new Error("Incomplete: the DeepSeek runtime package list names no Node version.");
  }
  const seen = new Set();
  const packages = doc.packages.map((pkg) => {
    if (typeof pkg?.name !== "string" || !pkg.name || typeof pkg?.version !== "string" || !pkg.version) {
      throw new Error("Incomplete: a DeepSeek runtime package entry has no name or version.");
    }
    const purl = npmPurl(pkg.name, pkg.version);
    if (seen.has(purl)) throw new Error("Incomplete: the DeepSeek runtime package list repeats " + purl + ".");
    seen.add(purl);
    return { name: pkg.name, version: pkg.version, purl, license: typeof pkg.license === "string" ? pkg.license : null, type: "library" };
  });
  const node = {
    name: "node",
    version: doc.node.version,
    purl: "pkg:generic/node@" + doc.node.version,
    license: typeof doc.node.license === "string" ? doc.node.license : "MIT",
    type: "application",
  };
  return { packages, node, count: packages.length, localCount: doc.localCount, upstream: doc.upstream ?? null };
}

export function inventory(sources) {
  const seen = new Map();
  for (const source of sources) {
    if (source.packages.length === 0) throw new Error(`Incomplete: ${source.file} listed nothing.`);
    for (const entry of source.packages) seen.set(entry.purl, entry);
  }
  const components = [...seen.values()]
    .sort((left, right) => left.purl.localeCompare(right.purl))
    .map(({ type, name, version, purl, license }) => {
      const component = { type: type ?? "library", name, version, purl, "bom-ref": purl };
      const licenses = licenseEntries(license);
      if (licenses) component.licenses = licenses;
      return component;
    });
  return { bomFormat: "CycloneDX", specVersion: "1.5", version: 1, components };
}

export function checksums(assets) {
  if (assets.length === 0) throw new Error("Incomplete: no assets to sum.");
  return assets
    .map((asset) => `${createHash("sha256").update(readFileSync(asset)).digest("hex")}  ${basename(asset)}\n`)
    .join("");
}

function main() {
  const [out, ...assets] = process.argv.slice(2);
  if (!out) throw new Error("Usage: release-evidence.mjs <out-dir> <asset>...");
  const read = (file) => readFileSync(join(root, file), "utf8");
  const sources = [
    { file: "Cargo.lock", packages: cargoPackages(read("Cargo.lock")) },
    { file: "desktop/src-tauri/Cargo.lock", packages: cargoPackages(read("desktop/src-tauri/Cargo.lock")) },
    { file: "web/package-lock.json", packages: npmPackages(read("web/package-lock.json")) },
  ];
  const required = process.env.ORBYN_REQUIRE_DEEPSEEK === "1";
  const runtimeText = existsSync(join(root, RUNTIME_PACKAGES)) ? read(RUNTIME_PACKAGES) : null;
  if (required && !runtimeText) {
    throw new Error("Incomplete: no bundled DeepSeek runtime package list at " + RUNTIME_PACKAGES + "; build and stage the runtime before writing release evidence.");
  }
  const runtime = runtimeText ? runtimePackages(runtimeText) : null;
  if (runtime) sources.push({ file: RUNTIME_PACKAGES, packages: [...runtime.packages, runtime.node] });
  mkdirSync(out, { recursive: true });
  writeFileSync(join(out, "SHA256SUMS"), checksums(assets));
  writeFileSync(join(out, "sbom.cdx.json"), `${JSON.stringify(inventory(sources), null, 2)}\n`);
  const runtimeInventory = runtime ? inventory([{ file: RUNTIME_PACKAGES, packages: [...runtime.packages, runtime.node] }]) : null;
  if (runtimeInventory) {
    writeFileSync(join(out, "deepseek-runtime.cdx.json"), `${JSON.stringify(runtimeInventory, null, 2)}\n`);
    copyFileSync(join(root, RUNTIME_PACKAGES), join(out, "deepseek-runtime-packages.json"));
    if (existsSync(join(root, RUNTIME_MANIFEST))) copyFileSync(join(root, RUNTIME_MANIFEST), join(out, "deepseek-runtime-SOURCE_MANIFEST.json"));
  }
  console.log(
    `Summed ${assets.length} assets and listed ${sources.map((source) => `${source.packages.length} from ${source.file}`).join(", ")}.` +
      (runtime ? ` DeepSeek runtime SBOM: ${runtime.count} packages + Node ${runtime.node.version}.` : " No bundled DeepSeek runtime package list was present."),
  );
}

if (process.argv[1] === fileURLToPath(import.meta.url)) main();
