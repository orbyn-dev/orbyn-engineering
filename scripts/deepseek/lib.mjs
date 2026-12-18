// Shared DeepSeek Harness bundled-runtime helpers: the pin, its checksums, the
// runtime directory manifest and its verification. Pure Node, no dependencies, so
// release checks and the build run anywhere Node runs.
import { createHash } from "node:crypto";
import { existsSync, lstatSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { isAbsolute, join, relative, sep } from "node:path";

/** Schema version of a staged runtime's `runtime.json`. */
export const RUNTIME_SCHEMA = 1;
/** Directory name of the runtime inside an Orbyn package's resources. */
export const RUNTIME_DIR = "deepseek";
/** The one profile Orbyn boots. */
export const PROFILE = "acp";
/** Files a stage never lists in its own integrity manifest. */
export const SELF_FILES = new Set(["runtime.json", "runtime.files.sha256"]);
/** Per-file manifest inside a stage, beside `runtime.json`. */
export const FILES_MANIFEST = "runtime.files.sha256";
/** OS metadata that may appear beside a stage and is never part of it. */
export const IGNORED_NAMES = new Set([".DS_Store", "Thumbs.db", "desktop.ini"]);
/** Files every stage must carry. */
export const REQUIRED_NOTICES = ["LICENSE", "THIRD_PARTY_NOTICES.md", "NOTICE.md", "SOURCE_MANIFEST.json", "node/LICENSE"];
export const MAX_MANIFEST_BYTES = 16 * 1024 * 1024;
/** Build hosts whose consumer dependency graph is pinned (Node platform-arch). */
export const CONSUMER_TARGETS = ["darwin-arm64", "darwin-x64", "win32-x64", "win32-arm64"];
/** Repository-relative directory holding the compressed consumer lockfiles. */
export const CONSUMER_LOCKS_DIR = "scripts/deepseek/locks/";

export function sha256Bytes(bytes) {
  return createHash("sha256").update(bytes).digest("hex");
}

export function sha256File(path) {
  return sha256Bytes(readFileSync(path));
}

/** Parses a `major.minor.patch` version, with an optional leading v. */
export function parseVersion(text) {
  const clean = String(text).trim().replace(/^v/, "");
  const match = /^(\d+)\.(\d+)\.(\d+)$/.exec(clean);
  return match ? [Number(match[1]), Number(match[2]), Number(match[3])] : null;
}

function compareVersions(left, right) {
  for (let index = 0; index < 3; index += 1) {
    if (left[index] !== right[index]) return left[index] < right[index] ? -1 : 1;
  }
  return 0;
}

/**
 * Whether `version` satisfies a Node engines range such as `^24.22.3 || >=26.13.1`.
 * Supports the comparator forms the upstream manifest uses: `||` alternatives,
 * space-separated comparators, `^`, `>=`, `>`, `<=`, `<` and an exact version.
 */
export function satisfiesRange(version, range) {
  const actual = parseVersion(version);
  if (!actual) return false;
  return String(range)
    .split("||")
    .map((part) => part.trim())
    .filter(Boolean)
    .some((alternative) =>
      alternative.split(/\s+/).every((token) => {
        const match = /^(\^|>=|<=|>|<|=)?\s*v?(\d+\.\d+\.\d+)$/.exec(token);
        if (!match) return false;
        const wanted = parseVersion(match[2]);
        const order = compareVersions(actual, wanted);
        switch (match[1] ?? "") {
          case "^":
            if (order < 0) return false;
            if (wanted[0] > 0) return actual[0] === wanted[0];
            if (wanted[1] > 0) return actual[0] === 0 && actual[1] === wanted[1];
            return actual[0] === 0 && actual[1] === 0 && actual[2] === wanted[2];
          case ">=":
            return order >= 0;
          case ">":
            return order > 0;
          case "<=":
            return order <= 0;
          case "<":
            return order < 0;
          default:
            return order === 0;
        }
      }),
    );
}

/** Reads and structurally validates a pin file; returns `{ pin, active, name, pinPath }`. */
export function readPin(pinPath) {
  const pin = JSON.parse(readFileSync(pinPath, "utf8"));
  if (pin?.schemaVersion !== 1) throw new Error("deepseek pin: schemaVersion must be 1.");
  for (const field of ["product", "package", "repository", "license", "active", "pins"]) {
    if (typeof pin[field] !== "string" && field !== "pins") throw new Error(`deepseek pin: missing ${field}.`);
  }
  const name = pin.active;
  const active = pin?.pins?.[name];
  if (!active || typeof active !== "object") throw new Error(`deepseek pin: active pin ${name} is missing.`);
  requirePinFields(active, name);
  const production = pin?.pins?.production;
  if (production !== null && production !== undefined) requirePinFields(production, "production");
  requireUpstreamCheck(pin);
  return { pin, active, name, pinPath };
}

function requireHex(value, length, label) {
  if (typeof value !== "string" || value.length !== length || !/^[0-9a-f]+$/.test(value)) {
    throw new Error(`deepseek pin: ${label} must be ${length} lowercase hex characters.`);
  }
}

function requirePinFields(pin, name) {
  for (const field of ["tag", "commit", "version", "source", "lockfile", "toolchain"]) {
    if (pin?.[field] === undefined) throw new Error(`deepseek pin: ${name} is missing ${field}.`);
  }
  if (!/^dsh-v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(pin.tag)) throw new Error(`deepseek pin: ${name} tag is not a dsh release tag.`);
  requireHex(pin.commit, 40, `${name}.commit`);
  if (pin.tag !== `dsh-v${pin.version}`) throw new Error(`deepseek pin: ${name} tag and version disagree.`);
  requireHex(pin.source?.sha256, 64, `${name}.source.sha256`);
  if (!Number.isSafeInteger(pin.source?.bytes) || pin.source.bytes <= 0) throw new Error(`deepseek pin: ${name} source.bytes is invalid.`);
  requireHex(pin.lockfile?.sha256, 64, `${name}.lockfile.sha256`);
  if (!Array.isArray(pin.patches)) throw new Error(`deepseek pin: ${name}.patches must be an array.`);
  if (typeof pin.toolchain?.node?.engines !== "string" || typeof pin.toolchain?.pnpm?.build !== "string") {
    throw new Error(`deepseek pin: ${name}.toolchain is incomplete.`);
  }
  requireConsumerLocks(pin.consumerLocks, name);
  if (pin.productionQualified === true && !pin.qualifiedAt) throw new Error(`deepseek pin: ${name} is marked qualified without qualifiedAt.`);
}

/** Validates the four pinned consumer lock entries; the lock files themselves are checked by verify-pin and the build. */
function requireConsumerLocks(locks, name) {
  if (locks === null || typeof locks !== "object" || Array.isArray(locks)) {
    throw new Error(`deepseek pin: ${name}.consumerLocks must be an object.`);
  }
  for (const target of CONSUMER_TARGETS) {
    const entry = locks[target];
    if (entry === null || typeof entry !== "object" || Array.isArray(entry)) {
      throw new Error(`deepseek pin: ${name}.consumerLocks.${target} is missing.`);
    }
    if (
      typeof entry.file !== "string" ||
      !entry.file.startsWith(CONSUMER_LOCKS_DIR) ||
      !/^[a-z0-9._-]+\.yaml\.gz$/.test(entry.file.slice(CONSUMER_LOCKS_DIR.length))
    ) {
      throw new Error(`deepseek pin: ${name}.consumerLocks.${target}.file must be a compressed lock under ${CONSUMER_LOCKS_DIR}.`);
    }
    requireHex(entry.sha256, 64, `${name}.consumerLocks.${target}.sha256`);
  }
  for (const key of Object.keys(locks)) {
    if (!CONSUMER_TARGETS.includes(key)) throw new Error(`deepseek pin: ${name}.consumerLocks has unknown target ${key}.`);
  }
}

function requireDate(value, label) {
  if (typeof value !== "string" || !/^\d{4}-\d{2}-\d{2}$/.test(value) || Number.isNaN(Date.parse(`${value}T00:00:00Z`))) {
    throw new Error(`deepseek pin: ${label} must be a YYYY-MM-DD date.`);
  }
}

/** Validates the recorded upstream recheck snapshot; it never changes the active pin. */
function requireUpstreamCheck(pin) {
  const check = pin?.upstreamCheck;
  if (check === undefined) return;
  if (check === null || typeof check !== "object" || Array.isArray(check)) throw new Error("deepseek pin: upstreamCheck must be an object.");
  requireDate(check.checkedAt, "upstreamCheck.checkedAt");
  if (typeof check.latestTag !== "string" || !/^dsh-v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(check.latestTag)) {
    throw new Error("deepseek pin: upstreamCheck.latestTag is not a dsh release tag.");
  }
  requireHex(check.latestTagCommit, 40, "upstreamCheck.latestTagCommit");
  requireHex(check.master, 40, "upstreamCheck.master");
  for (const field of ["latestTagDate", "masterDate"]) {
    if (check[field] !== undefined) requireDate(check[field], `upstreamCheck.${field}`);
  }
}

/** SHA-256 of the canonical JSON of the local patch list. */
export function patchesDigest(patches) {
  return sha256Bytes(Buffer.from(JSON.stringify(patches ?? []), "utf8"));
}

/** Lists regular files under `root`, relative POSIX paths, sorted. Symlinks and special files are returned in `irregular`. */
export function walkFiles(root, { ignore = IGNORED_NAMES } = {}) {
  const files = [];
  const irregular = [];
  const visit = (dir, prefix) => {
    const entries = readdirSync(dir, { withFileTypes: true }).sort((left, right) => left.name.localeCompare(right.name));
    for (const entry of entries) {
      if (ignore.has(entry.name)) continue;
      const full = join(dir, entry.name);
      const rel = prefix ? `${prefix}/${entry.name}` : entry.name;
      const kind = lstatSync(full);
      if (kind.isSymbolicLink()) irregular.push({ path: rel, kind: "symlink" });
      else if (kind.isDirectory()) visit(full, rel);
      else if (kind.isFile()) files.push(rel);
      else irregular.push({ path: rel, kind: "special" });
    }
  };
  visit(root, "");
  return { files, irregular };
}

/** Removes pnpm's install bookkeeping from a staged consumer tree: it records install times, paths and policy exclusions, and the runtime never reads it. */
export function stripPnpmMetadata(appDir) {
  rmSync(join(appDir, "pnpm-workspace.yaml"), { force: true });
  for (const name of [".modules.yaml", ".pnpm-workspace-state-v1.json"]) {
    rmSync(join(appDir, "node_modules", name), { force: true });
  }
}

/** Parses a `sha256sum`-format manifest: `<hex>  <path>` lines. */
export function parseFilesManifest(text) {
  const entries = new Map();
  for (const [index, line] of String(text).split(/\r?\n/).entries()) {
    if (line === "") continue;
    const match = /^([0-9a-f]{64})  (.+)$/.exec(line);
    if (!match) throw new Error(`files manifest line ${index + 1} is malformed.`);
    if (entries.has(match[2])) throw new Error(`files manifest lists ${match[2]} twice.`);
    entries.set(match[2], match[1]);
  }
  return entries;
}

/** Serializes a `sha256sum`-format manifest, sorted by path. */
export function formatFilesManifest(entries) {
  return [...entries.entries()]
    .sort(([left], [right]) => left.localeCompare(right))
    .map(([path, digest]) => `${digest}  ${path}\n`)
    .join("");
}

/**
 * Writes a stage's integrity manifest and `runtime.json`. Every regular file
 * under `dir` except the two manifest files themselves is listed; call this after
 * all other files are in place.
 */
export function writeRuntimeManifest(dir, manifest) {
  const { files, irregular } = walkFiles(dir);
  if (irregular.length > 0) throw new Error(`Cannot stage a ${irregular[0].kind} at ${irregular[0].path}.`);
  const entries = new Map();
  for (const path of files) {
    if (SELF_FILES.has(path)) continue;
    entries.set(path, sha256File(join(dir, ...path.split("/"))));
  }
  const text = formatFilesManifest(entries);
  writeFileSync(join(dir, FILES_MANIFEST), text);
  const full = {
    ...manifest,
    schemaVersion: RUNTIME_SCHEMA,
    fileCount: entries.size,
    filesDigest: sha256Bytes(Buffer.from(text, "utf8")),
  };
  writeFileSync(join(dir, "runtime.json"), JSON.stringify(full, null, 2) + "\n");
  return full;
}

/** Validates a relative path inside a stage: no absolute path, no `..`, forward slashes only. */
export function safeRelativePath(path) {
  if (typeof path !== "string" || path.length === 0 || path.length > 1024) return false;
  if (isAbsolute(path) || path.includes("\\") || path.includes("\0")) return false;
  return path.split("/").every((part) => part !== "" && part !== "." && part !== "..");
}

function readBounded(path, label) {
  const meta = statSync(path);
  if (!meta.isFile() || meta.size > MAX_MANIFEST_BYTES) throw new Error(`${label} is missing or too large.`);
  return readFileSync(path, "utf8");
}

/**
 * Verifies a staged runtime directory against itself and, when given, a pin.
 * Throws on the first problem; returns the parsed manifest and its resolved paths.
 */
export function verifyRuntimeDir(dir, { pin, pinName = "candidate", platform = process.platform, arch = process.arch } = {}) {
  if (!existsSync(dir)) throw new Error(`DeepSeek runtime directory is missing: ${dir}.`);
  const manifestPath = join(dir, "runtime.json");
  const manifest = JSON.parse(readBounded(manifestPath, "runtime.json"));
  if (manifest?.schemaVersion !== RUNTIME_SCHEMA) throw new Error(`runtime.json schemaVersion must be ${RUNTIME_SCHEMA}.`);
  if (manifest.product !== "deepseek-harness") throw new Error("runtime.json is not a DeepSeek Harness runtime.");
  if (manifest.profile !== PROFILE) throw new Error(`runtime.json profile must be ${PROFILE}.`);
  if (manifest.platform !== platform || manifest.arch !== arch) {
    throw new Error(`runtime.json is for ${manifest.platform}-${manifest.arch}, not ${platform}-${arch}.`);
  }
  const upstream = manifest.upstream ?? {};
  if (pin) {
    if (upstream.tag !== pin.tag || upstream.commit !== pin.commit || upstream.version !== pin.version) {
      throw new Error(`runtime.json names ${upstream.tag ?? "?"} (${upstream.commit ?? "?"}), not the active pin ${pin.tag} (${pin.commit}).`);
    }
    if (upstream.sourceSha256 !== pin.source.sha256) throw new Error("runtime.json source checksum differs from the pin.");
    if (upstream.lockfileSha256 !== pin.lockfile.sha256) throw new Error("runtime.json lockfile checksum differs from the pin.");
    if (upstream.patchesDigest !== patchesDigest(pin.patches)) throw new Error("runtime.json patch digest differs from the pin.");
  }
  for (const field of ["entry", "nodeExecutable"]) {
    if (!safeRelativePath(manifest[field])) throw new Error(`runtime.json ${field} is not a safe relative path.`);
  }
  if (!safeRelativePath(manifest.filesManifest ?? FILES_MANIFEST)) throw new Error("runtime.json filesManifest is not a safe relative path.");
  if (!satisfiesRange(manifest.node?.version, pin?.toolchain?.node?.engines ?? manifest.node?.engines ?? ">=0.0.0")) {
    throw new Error(`Bundled Node ${manifest.node?.version} does not satisfy the upstream engines range.`);
  }
  if (manifest.node?.executable !== manifest.nodeExecutable) throw new Error("runtime.json node.executable and nodeExecutable disagree.");
  if (!manifest.entry.startsWith("app/")) throw new Error("runtime.json entry must sit inside the staged app/ folder.");
  const manifestText = readBounded(join(dir, manifest.filesManifest ?? FILES_MANIFEST), "runtime.files.sha256");
  const listed = parseFilesManifest(manifestText);
  if (manifest.fileCount !== listed.size) throw new Error(`runtime.json fileCount ${manifest.fileCount} differs from the manifest's ${listed.size} files.`);
  if (manifest.filesDigest !== sha256Bytes(Buffer.from(manifestText, "utf8"))) throw new Error("runtime.json filesDigest differs from runtime.files.sha256.");
  for (const notice of REQUIRED_NOTICES) {
    if (!listed.has(notice)) throw new Error(`The stage is missing required notice ${notice}.`);
  }
  if (!listed.has(manifest.entry)) throw new Error(`The stage is missing its entry point ${manifest.entry}.`);
  if (!listed.has(manifest.nodeExecutable)) throw new Error(`The stage is missing its Node executable ${manifest.nodeExecutable}.`);
  const expectedConsumerLock = pin?.consumerLocks?.[`${platform}-${arch}`]?.sha256;
  if (expectedConsumerLock) {
    for (const [file, read] of [
      ["SOURCE_MANIFEST.json", (doc) => doc?.build?.consumerLockfileSha256],
      ["runtime-packages.json", (doc) => doc?.closure?.consumerLockfileSha256],
    ]) {
      let doc;
      try {
        doc = JSON.parse(readBounded(join(dir, file), file));
      } catch (error) {
        throw new Error(`The stage has no readable ${file} to check its consumer lock: ${error.message}`);
      }
      const actual = read(doc);
      if (actual !== expectedConsumerLock) {
        throw new Error(`${file} consumerLockfileSha256 is ${actual ?? "missing"}, not the pinned consumer lock ${expectedConsumerLock} for ${platform}-${arch}.`);
      }
    }
  }
  for (const [path, digest] of listed) {
    if (!safeRelativePath(path)) throw new Error(`The stage manifest lists an unsafe path: ${path}.`);
    if (SELF_FILES.has(path)) throw new Error(`The stage manifest must not list ${path}.`);
    const full = join(dir, ...path.split("/"));
    let meta;
    try {
      meta = lstatSync(full);
    } catch {
      throw new Error(`The stage is missing ${path}.`);
    }
    if (meta.isSymbolicLink()) throw new Error(`The stage contains a symbolic link at ${path}.`);
    if (!meta.isFile()) throw new Error(`The stage entry ${path} is not a regular file.`);
    const actual = sha256File(full);
    if (actual !== digest) throw new Error(`The stage file ${path} was altered.`);
  }
  const { files, irregular } = walkFiles(dir);
  if (irregular.length > 0) throw new Error(`The stage contains a ${irregular[0].kind} at ${irregular[0].path}.`);
  const extras = files.filter((path) => !SELF_FILES.has(path) && !listed.has(path));
  if (extras.length > 0) throw new Error(`The stage contains unlisted file ${extras[0]}.`);
  const missing = [...listed.keys()].filter((path) => !files.includes(path));
  if (missing.length > 0) throw new Error(`The stage is missing ${missing[0]}.`);
  return {
    dir,
    manifest,
    listed,
    entryPath: join(dir, ...manifest.entry.split("/")),
    nodePath: join(dir, ...manifest.nodeExecutable.split("/")),
    files,
  };
}

/** POSIX-ish relative path of `child` under `root`, or throws when it escapes. */
export function relativeInside(root, child) {
  const rel = relative(root, child);
  if (rel === "" || rel.startsWith("..") || isAbsolute(rel)) throw new Error(`${child} is outside ${root}.`);
  return rel.split(sep).join("/");
}
