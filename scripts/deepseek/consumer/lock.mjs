// Committed consumer dependency locks.
//
// The release runtime installs @deepseek-ai/dsh and its vendor closure from
// tarballs packed in this build, and everything they depend on from npm. Those
// external ranges used to resolve against the live registry on every build, so a
// publish between runs could change the staged runtime without any repository
// change. A committed lockfile per OS fixes the whole transitive graph: the build
// copies it into the throwaway consumer and runs pnpm install --frozen-lockfile.
//
// The lock is stored gzipped because pnpm-lock.yaml is ~19.6k lines and belongs
// under the PR size gate. Its sha256 (of the decompressed YAML) is pinned per target
// in scripts/deepseek-pin.json and also appears as consumerLockfileSha256 in the
// staged SOURCE_MANIFEST.json and runtime-packages.json.
//
// The committed lock is normalised: integrities for the local file:../pack-* tarballs
// are stripped, while every external package keeps its integrity. Local tarball
// bytes vary between build hosts (their generated client type maps carry build
// paths), but those maps are pruned from the runtime; the local packages come from
// the pinned source in the same build and are verified by the runtime manifest.
// External packages come from npm and must match the pinned integrity exactly.
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { gunzipSync, gzipSync } from "node:zlib";
import { CONSUMER_LOCKS_DIR, CONSUMER_TARGETS, readPin, sha256Bytes, sha256File } from "../lib.mjs";

export { CONSUMER_TARGETS };

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = resolve(HERE, "../../..");
const GZIP_HEADER = Buffer.from([0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x03]);
const LOCAL_RESOLUTION = /resolution: \{integrity: sha512-[A-Za-z0-9+/=]+, tarball: file:\.\.\/(pack-(?:dsh|vendor)\/[^}]+)\}/g;
const LOCAL_TARBALL = /tarball: file:\.\.\/(pack-(?:dsh|vendor)\/[^}]+)/g;
const ABSOLUTE_PATH = /(?:^|[\s'"(/=])(?:\/(?:Users|private|tmp|home|var)\/|[A-Za-z]:[\\/])/m;

/** Node platform-arch key used by the pin's consumerLocks object. */
export function consumerTarget(platform = process.platform, arch = process.arch) {
  return platform + "-" + arch;
}

/** Normalises a pnpm lockfile: strips local-tarball integrities, rejects build paths and non-portable file: specifiers. */
export function normalizeConsumerLock(text) {
  if (typeof text !== "string" || text.length === 0) throw new Error("The consumer lockfile is empty.");
  if (!/^lockfileVersion: '9\.0'/m.test(text)) throw new Error("The consumer lockfile is not pnpm lockfileVersion 9.0.");
  let normalized = text.replace(LOCAL_RESOLUTION, "resolution: {tarball: file:../$1}");
  if (/resolution: \{integrity: [^}]*tarball: file:\.\.\/pack-(?:dsh|vendor)\//.test(normalized)) {
    throw new Error("The consumer lockfile still records an integrity for a local pack tarball.");
  }
  if (ABSOLUTE_PATH.test(normalized)) throw new Error("The consumer lockfile contains an absolute build path.");
  for (const match of normalized.matchAll(/file:[^\s'"()]+/g)) {
    if (!/^file:\.\.\/pack-(?:dsh|vendor)\//.test(match[0])) {
      throw new Error("The consumer lockfile has a non-portable file: specifier: " + match[0]);
    }
  }
  const local = [...normalized.matchAll(LOCAL_TARBALL)].length;
  const external = (normalized.match(/integrity: sha512-/g) ?? []).length;
  if (local === 0 || external === 0) throw new Error("The consumer lockfile has no local tarballs or no external integrities to pin.");
  return normalized;
}

/** Deterministic gzip encoding: fixed header (mtime 0, XFL 2, OS 3), level 9. */
export function encodeConsumerLock(text) {
  const normalized = normalizeConsumerLock(text);
  const raw = gzipSync(Buffer.from(normalized, "utf8"), { level: 9 });
  if (raw.length < 10 || raw[0] !== 0x1f || raw[1] !== 0x8b) throw new Error("pnpm gzip output has no gzip header.");
  GZIP_HEADER.copy(raw, 0, 0, 10);
  return raw;
}

/** Decodes a committed compressed consumer lockfile. */
export function decodeConsumerLock(buffer) {
  return gunzipSync(buffer).toString("utf8");
}

/** Looks up and validates one target's pin entry. */
export function consumerLockEntry(active, target) {
  const entry = active?.consumerLocks?.[target];
  if (entry === null || typeof entry !== "object" || Array.isArray(entry)) {
    throw new Error("deepseek pin: no consumer lock is pinned for " + target + ".");
  }
  return entry;
}

/** Reads, decompresses and verifies the committed consumer lock for one target. */
export function readConsumerLock(active, target = consumerTarget(), { root = REPO_ROOT } = {}) {
  const entry = consumerLockEntry(active, target);
  if (typeof entry.file !== "string" || !entry.file.startsWith(CONSUMER_LOCKS_DIR) || entry.file.includes("..")) {
    throw new Error("deepseek pin: consumer lock file for " + target + " must stay under " + CONSUMER_LOCKS_DIR + ".");
  }
  if (!/^[0-9a-f]{64}$/.test(entry.sha256 ?? "")) throw new Error("deepseek pin: consumer lock sha256 for " + target + " is invalid.");
  const path = join(root, ...entry.file.split("/"));
  if (!existsSync(path)) throw new Error("The committed consumer lock " + entry.file + " for " + target + " is missing.");
  const text = decodeConsumerLock(readFileSync(path));
  if (normalizeConsumerLock(text) !== text) {
    throw new Error("The committed consumer lock " + entry.file + " is not normalised; regenerate it with --update-consumer-lock.");
  }
  const actual = sha256Bytes(Buffer.from(text, "utf8"));
  if (actual !== entry.sha256) {
    throw new Error("The committed consumer lock " + entry.file + " for " + target + " is " + actual + ", not the pinned " + entry.sha256 + ".");
  }
  return { target, file: entry.file, path, sha256: actual, text };
}

/** Verifies every pinned target's lock; targets sharing one file must agree. */
export function verifyConsumerLocks(active, { root = REPO_ROOT } = {}) {
  const files = new Map();
  const targets = {};
  for (const target of CONSUMER_TARGETS) {
    const lock = readConsumerLock(active, target, { root });
    const previous = files.get(lock.file);
    if (previous && previous !== lock.sha256) throw new Error("Targets sharing " + lock.file + " pin different checksums.");
    files.set(lock.file, lock.sha256);
    targets[target] = {
      file: lock.file,
      sha256: lock.sha256,
      bytes: Buffer.byteLength(lock.text, "utf8"),
      localTarballs: [...lock.text.matchAll(LOCAL_TARBALL)].length,
      externalIntegrities: (lock.text.match(/integrity: sha512-/g) ?? []).length,
    };
  }
  return { targets, files: [...files.keys()] };
}

/** Refreshes one target's committed lock (and any targets sharing its file), then updates the pin's expected hash. */
export function updatePinnedConsumerLock(pinPath, target, lockText, { root = resolve(dirname(pinPath), "..") } = {}) {
  const pin = JSON.parse(readFileSync(pinPath, "utf8"));
  const activeName = pin.active;
  const active = pin?.pins?.[activeName];
  const entry = consumerLockEntry(active, target);
  if (typeof entry.file !== "string" || !entry.file.startsWith(CONSUMER_LOCKS_DIR) || entry.file.includes("..")) {
    throw new Error("deepseek pin: consumer lock file for " + target + " must stay under " + CONSUMER_LOCKS_DIR + ".");
  }
  const normalized = normalizeConsumerLock(lockText);
  const encoded = encodeConsumerLock(normalized);
  const path = join(root, ...entry.file.split("/"));
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, encoded);
  const sha256 = sha256Bytes(Buffer.from(normalized, "utf8"));
  for (const candidate of Object.values(active.consumerLocks)) {
    if (candidate.file === entry.file) candidate.sha256 = sha256;
  }
  writeFileSync(pinPath, JSON.stringify(pin, null, 2) + "\n");
  return { target, file: entry.file, sha256, encodedBytes: encoded.length, lockBytes: Buffer.byteLength(normalized, "utf8") };
}

function parseArgs(argv) {
  const options = { pin: join(REPO_ROOT, "scripts", "deepseek-pin.json"), root: REPO_ROOT };
  for (let index = 0; index < argv.length; index += 1) {
    const token = argv[index];
    const value = () => {
      if (argv[index + 1] === undefined) throw new Error(token + " needs a value.");
      return argv[(index += 1)];
    };
    switch (token) {
      case "--pin": options.pin = resolve(value()); break;
      case "--root": options.root = resolve(value()); break;
      case "--encode": options.encode = resolve(value()); break;
      case "--out": options.out = resolve(value()); break;
      case "--check": options.check = true; break;
      case "--json": options.json = true; break;
      default: throw new Error("Unknown option " + token + ".");
    }
  }
  return options;
}

async function main() {
  const options = parseArgs(process.argv.slice(2));
  if (options.encode) {
    if (!options.out) throw new Error("--encode needs --out <file.yaml.gz>.");
    const raw = readFileSync(options.encode, "utf8");
    const encoded = encodeConsumerLock(raw);
    mkdirSync(dirname(options.out), { recursive: true });
    writeFileSync(options.out, encoded);
    const normalized = normalizeConsumerLock(raw);
    const sha256 = sha256Bytes(Buffer.from(normalized, "utf8"));
    console.log(JSON.stringify({ out: options.out, sha256, lockBytes: Buffer.byteLength(normalized, "utf8"), encodedBytes: encoded.length }, null, 2));
    return;
  }
  const { pin, active, name } = readPin(options.pin);
  const report = verifyConsumerLocks(active, { root: options.root });
  if (options.json) console.log(JSON.stringify({ active: name, ...report }, null, 2));
  else {
    console.log("Consumer locks verified for " + name + " (" + pin.repository + "):");
    for (const [target, info] of Object.entries(report.targets)) {
      console.log("  " + target + ": " + info.file + " " + info.sha256 + " (" + info.bytes + " bytes, " + info.localTarballs + " local tarballs, " + info.externalIntegrities + " external integrities)");
    }
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch((error) => {
    console.error("Consumer lock check failed: " + (error?.message ?? error));
    process.exitCode = 1;
  });
}
