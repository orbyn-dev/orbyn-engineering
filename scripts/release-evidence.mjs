// Writes what a release must carry beside its files: a SHA-256 for each asset and a
// CycloneDX inventory from the lockfiles and, when the package carries one, the
// bundled DeepSeek runtime's installed package list. A release with nothing to list
// fails: an empty scan is an incomplete one, never a clean one.
//
// Lockfiles carry no license metadata, so the inventory enriches what it can from
// local, authoritative files: the npm lockfile's own license fields, installed
// package manifests and LICENSE texts in web/node_modules, and Cargo crate manifests
// under the local Cargo home (registry sources, git checkouts and cached .crate
// archives). A license is recorded only when one of those files states it; anything
// not evidenced stays without a license field. No network or registry lookup is made,
// and components are sorted with a deterministic source label per license.
// Usage: node scripts/release-evidence.mjs <out-dir> <asset>...
import { createHash } from "node:crypto";
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { gunzipSync } from "node:zlib";
import { installedLicense, licenseOf } from "./deepseek/sbom.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const RUNTIME_PACKAGES = join("build", "deepseek", "runtime-packages.json");
const RUNTIME_MANIFEST = join("build", "deepseek", "SOURCE_MANIFEST.json");
const NPM_SCOPE = "@";

function npmPurl(name, version) {
  return "pkg:npm/" + name.replace(NPM_SCOPE, "%40") + "@" + version;
}

/** The local Cargo home that holds crate manifests; no download is triggered. */
export function defaultCargoHome(env = process.env) {
  const configured = typeof env.CARGO_HOME === "string" ? env.CARGO_HOME.trim() : "";
  return configured || join(homedir(), ".cargo");
}

/** `[[package]]` entries from a Cargo.lock, with evidence from the crate manifest index when present. */
export function cargoPackages(text, { licenses = null } = {}) {
  return text
    .split("[[package]]")
    .slice(1)
    .map((block) => ({
      name: /^name = "(.+)"$/m.exec(block)?.[1],
      version: /^version = "(.+)"$/m.exec(block)?.[1],
      external: /^source = /m.test(block),
    }))
    .filter((entry) => entry.name && entry.version && entry.external)
    .map(({ name, version }) => {
      const purl = `pkg:cargo/${name}@${version}`;
      const evidence = licenses?.get(`${name}@${version}`) ?? null;
      return { name, version, purl, license: evidence?.license ?? null, licenseSource: evidence?.source ?? null };
    });
}

/** Installed packages from an npm lockfile, version 2 or later, with license evidence. */
export function npmPackages(text, { modulesDir = null, sourceFile = "web/package-lock.json", installedPrefix = "web/node_modules" } = {}) {
  return Object.entries(JSON.parse(text).packages ?? {})
    .filter(([path, entry]) => path.includes("node_modules/") && entry.version && !entry.link)
    .map(([path, entry]) => {
      const name = path.slice(path.lastIndexOf("node_modules/") + "node_modules/".length);
      let license = licenseOf(entry);
      let licenseSource = license ? `${sourceFile}#${path}` : null;
      if (!license && modulesDir) {
        const installed = installedLicense(modulesDir, name, entry.version);
        if (installed) {
          license = installed.license;
          licenseSource = `${installedPrefix}/${name}/${installed.source}`;
        }
      }
      return { name, version: entry.version, purl: npmPurl(name, entry.version), license, licenseSource };
    });
}

function section(toml, heading) {
  const marker = new RegExp("^\\[" + heading.replaceAll(".", "\\.") + "\\]\\s*$", "m");
  const found = marker.exec(toml);
  if (!found) return "";
  const rest = toml.slice(found.index + found[0].length);
  const next = /^\[/m.exec(rest);
  return next ? rest.slice(0, next.index) : rest;
}

function tomlString(body, key) {
  const found = new RegExp("^" + key + "\\s*=\\s*\"([^\"]+)\"", "m").exec(body);
  return found?.[1]?.trim() || null;
}

function inherits(body, key) {
  return new RegExp("^" + key + "\\s*(\\.workspace\\s*=\\s*true|=\\s*\\{\\s*workspace\\s*=\\s*true\\s*\\})", "m").test(body);
}

/** name, version and license of a Cargo package manifest, resolving workspace inheritance when a root is supplied. */
function cargoManifest(toml, workspaceToml = null) {
  const body = section(toml, "package");
  if (!body) return null;
  const name = tomlString(body, "name");
  if (!name) return null;
  const workspace = workspaceToml ? section(workspaceToml, "workspace.package") : "";
  let version = tomlString(body, "version");
  if (!version && workspace && inherits(body, "version")) version = tomlString(workspace, "version");
  let license = tomlString(body, "license");
  if (!license && workspace && inherits(body, "license")) license = tomlString(workspace, "license");
  return { name, version, license };
}

/** Read `<name>-<version>/Cargo.toml` from a cached .crate gzip tar without extracting it. */
export function crateManifestText(cratePath, name, version) {
  let data;
  try {
    data = gunzipSync(readFileSync(cratePath));
  } catch {
    return null;
  }
  const target = `${name}-${version}/Cargo.toml`;
  let offset = 0;
  while (offset + 512 <= data.length) {
    const header = data.subarray(offset, offset + 512);
    if (header.every((byte) => byte === 0)) break;
    const prefix = header.subarray(345, 500).toString("utf8").replace(/\0.*$/, "");
    const entry = (prefix ? prefix + "/" : "") + header.subarray(0, 100).toString("utf8").replace(/\0.*$/, "");
    const sizeText = header.subarray(124, 136).toString("utf8").replace(/\0.*$/, "").trim();
    const size = Number.parseInt(sizeText || "0", 8);
    if (!Number.isFinite(size) || size < 0) break;
    const kind = String.fromCharCode(header[156] || 48);
    const start = offset + 512;
    if (entry === target && (kind === "0" || kind === "\0")) {
      return data.subarray(start, start + size).toString("utf8");
    }
    offset = start + Math.ceil(size / 512) * 512;
  }
  return null;
}

function walkCargoManifests(dir, depth, out) {
  if (depth > 4) return;
  let entries;
  try {
    entries = readdirSync(dir, { withFileTypes: true });
  } catch {
    return;
  }
  for (const entry of entries.sort((left, right) => left.name.localeCompare(right.name))) {
    if (entry.name === "target" || entry.name === ".git" || entry.name === "node_modules") continue;
    const full = join(dir, entry.name);
    if (entry.isFile() && entry.name === "Cargo.toml") out.push(full);
    else if (entry.isDirectory()) walkCargoManifests(full, depth + 1, out);
  }
}

/**
 * Cargo crate licenses from local manifests only: registry sources, git checkouts (nested
 * workspace crates included) and cached .crate archives for any wanted crate still
 * unresolved. `wanted` is the set of `name@version` keys from the lockfiles; without it
 * all registry/git manifests found are indexed. Nothing not present locally is fetched.
 */
export function cargoLicenseIndex({ cargoHome = defaultCargoHome(), wanted = null } = {}) {
  const found = new Map();
  const add = (pkg, source) => {
    if (!pkg?.name || !pkg.version || !pkg.license) return;
    const key = `${pkg.name}@${pkg.version}`;
    if (wanted && !wanted.has(key)) return;
    if (!found.has(key)) found.set(key, { license: pkg.license, source });
  };
  const registrySrc = join(cargoHome, "registry", "src");
  if (existsSync(registrySrc)) {
    for (const index of readdirSync(registrySrc, { withFileTypes: true }).filter((entry) => entry.isDirectory()).map((entry) => entry.name).sort()) {
      const indexDir = join(registrySrc, index);
      for (const packageDir of readdirSync(indexDir, { withFileTypes: true }).filter((entry) => entry.isDirectory()).map((entry) => entry.name).sort()) {
        const manifest = join(indexDir, packageDir, "Cargo.toml");
        if (!existsSync(manifest)) continue;
        let toml;
        try {
          toml = readFileSync(manifest, "utf8");
        } catch {
          continue;
        }
        const pkg = cargoManifest(toml);
        if (pkg?.license) add(pkg, `cargo-registry:${pkg.name}-${pkg.version}/Cargo.toml`);
      }
    }
  }
  const gitCheckouts = join(cargoHome, "git", "checkouts");
  if (existsSync(gitCheckouts)) {
    for (const repo of readdirSync(gitCheckouts, { withFileTypes: true }).filter((entry) => entry.isDirectory()).map((entry) => entry.name).sort()) {
      const repoDir = join(gitCheckouts, repo);
      for (const rev of readdirSync(repoDir, { withFileTypes: true }).filter((entry) => entry.isDirectory()).map((entry) => entry.name).sort()) {
        const revDir = join(repoDir, rev);
        const workspaceRoot = join(revDir, "Cargo.toml");
        if (!existsSync(workspaceRoot)) continue;
        const workspaceToml = readFileSync(workspaceRoot, "utf8");
        const manifests = [];
        walkCargoManifests(revDir, 0, manifests);
        for (const manifest of manifests) {
          let toml;
          try {
            toml = readFileSync(manifest, "utf8");
          } catch {
            continue;
          }
          const pkg = cargoManifest(toml, workspaceToml);
          if (pkg?.license) add(pkg, `cargo-git:${pkg.name}-${pkg.version}/Cargo.toml`);
        }
      }
    }
  }
  const cacheRoot = join(cargoHome, "registry", "cache");
  if (wanted && existsSync(cacheRoot)) {
    const pending = [...wanted].filter((key) => !found.has(key)).sort();
    for (const key of pending) {
      const at = key.lastIndexOf("@");
      const name = key.slice(0, at);
      const version = key.slice(at + 1);
      for (const index of readdirSync(cacheRoot, { withFileTypes: true }).filter((entry) => entry.isDirectory()).map((entry) => entry.name).sort()) {
        const cratePath = join(cacheRoot, index, `${name}-${version}.crate`);
        if (!existsSync(cratePath)) continue;
        const toml = crateManifestText(cratePath, name, version);
        const pkg = toml ? cargoManifest(toml) : null;
        if (pkg?.license) {
          add(pkg, `cargo-cache:${name}-${version}.crate/Cargo.toml`);
          break;
        }
      }
    }
  }
  return found;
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

/** The components of a staged runtime's runtime-packages.json (written by scripts/deepseek/build-runtime.mjs): every installed package plus the bundled Node. */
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
    const license = typeof pkg.license === "string" && pkg.license.trim() !== "" ? pkg.license.trim() : null;
    return { name: pkg.name, version: pkg.version, purl, license, licenseSource: license ? `runtime-packages.json#${pkg.name}@${pkg.version}` : null, type: "library" };
  });
  const nodeLicense = typeof doc.node.license === "string" && doc.node.license.trim() !== "" ? doc.node.license.trim() : "MIT";
  const node = {
    name: "node",
    version: doc.node.version,
    purl: "pkg:generic/node@" + doc.node.version,
    license: nodeLicense,
    licenseSource: "runtime-packages.json#node",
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
    .map(({ type, name, version, purl, license, licenseSource }) => {
      const component = { type: type ?? "library", name, version, purl, "bom-ref": purl };
      const licenses = licenseEntries(license);
      if (licenses) {
        component.licenses = licenses;
        if (licenseSource) component.properties = [{ name: "orbyn:license-source", value: licenseSource }];
      }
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
  const cargoMain = read("Cargo.lock");
  const cargoDesktop = read("desktop/src-tauri/Cargo.lock");
  const cargoBase = [...cargoPackages(cargoMain), ...cargoPackages(cargoDesktop)];
  const cargoWanted = new Set(cargoBase.map((entry) => `${entry.name}@${entry.version}`));
  const crateLicenses = cargoLicenseIndex({ cargoHome: defaultCargoHome(), wanted: cargoWanted });
  const sources = [
    { file: "Cargo.lock", packages: cargoPackages(cargoMain, { licenses: crateLicenses }) },
    { file: "desktop/src-tauri/Cargo.lock", packages: cargoPackages(cargoDesktop, { licenses: crateLicenses }) },
    {
      file: "web/package-lock.json",
      packages: npmPackages(read("web/package-lock.json"), {
        modulesDir: join(root, "web", "node_modules"),
        sourceFile: "web/package-lock.json",
        installedPrefix: "web/node_modules",
      }),
    },
  ];
  const required = process.env.ORBYN_REQUIRE_DEEPSEEK === "1";
  const runtimeText = existsSync(join(root, RUNTIME_PACKAGES)) ? read(RUNTIME_PACKAGES) : null;
  if (required && !runtimeText) {
    throw new Error("Incomplete: no bundled DeepSeek runtime package list at " + RUNTIME_PACKAGES + "; build and stage the runtime before writing release evidence.");
  }
  const runtime = runtimeText ? runtimePackages(runtimeText) : null;
  if (runtime) sources.push({ file: RUNTIME_PACKAGES, packages: [...runtime.packages, runtime.node] });
  mkdirSync(out, { recursive: true });
  const bom = inventory(sources);
  const unlicensed = bom.components.filter((component) => !component.licenses || component.licenses.length === 0).length;
  writeFileSync(join(out, "SHA256SUMS"), checksums(assets));
  writeFileSync(join(out, "sbom.cdx.json"), `${JSON.stringify(bom, null, 2)}\n`);
  const runtimeInventory = runtime ? inventory([{ file: RUNTIME_PACKAGES, packages: [...runtime.packages, runtime.node] }]) : null;
  if (runtimeInventory) {
    writeFileSync(join(out, "deepseek-runtime.cdx.json"), `${JSON.stringify(runtimeInventory, null, 2)}\n`);
    copyFileSync(join(root, RUNTIME_PACKAGES), join(out, "deepseek-runtime-packages.json"));
    if (existsSync(join(root, RUNTIME_MANIFEST))) copyFileSync(join(root, RUNTIME_MANIFEST), join(out, "deepseek-runtime-SOURCE_MANIFEST.json"));
  }
  console.log(
    `Summed ${assets.length} assets and listed ${sources.map((source) => `${source.packages.length} from ${source.file}`).join(", ")}.` +
      ` CycloneDX: ${bom.components.length} components, ${bom.components.length - unlicensed} licensed, ${unlicensed} without a license field.` +
      (runtime ? ` DeepSeek runtime SBOM: ${runtime.count} packages + Node ${runtime.node.version}.` : " No bundled DeepSeek runtime package list was present."),
  );
}

if (process.argv[1] === fileURLToPath(import.meta.url)) main();
