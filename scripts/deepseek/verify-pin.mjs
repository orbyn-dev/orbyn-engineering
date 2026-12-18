// Verifies the active DeepSeek Harness pin against a clean clone: the commit and
// tag, the lockfile, license and notices checksums, the upstream build metadata,
// and the source archive checksum. A repository check with no clone checks only the
// pin's own shape.
//
// Usage: node scripts/deepseek/verify-pin.mjs [--source <clone>] [--pin <file>] [--json]
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { readPin, satisfiesRange, sha256Bytes, sha256File } from "./lib.mjs";
import { verifyConsumerLocks } from "./consumer/lock.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const DEFAULT_PIN = join(root, "scripts", "deepseek-pin.json");
const PATCH_FILE = /^[0-9a-f]{64}$/;

function git(cwd, args, encoding = "utf8") {
  return execFileSync("git", ["-C", cwd, ...args], { encoding, timeout: 180_000, maxBuffer: 64 * 1024 * 1024 });
}

/** The source archive bytes for the pin's commit, hashed as the pin records them. */
export function archiveFingerprint(clone, pin) {
  const bytes = git(clone, ["archive", "--format=tar.gz", `--prefix=${pin.source.archivePrefix}`, pin.commit], "buffer");
  return { bytes: bytes.length, sha256: sha256Bytes(bytes) };
}

/** Checks a clone against the active pin; returns the facts it proved. Throws on the first mismatch. */
export function verifySource(clone, pin, { checkArchive = true } = {}) {
  const head = git(clone, ["rev-parse", "HEAD"]).trim();
  if (head !== pin.commit) throw new Error(`The clone is at ${head}, not the pinned commit ${pin.commit}.`);
  const tag = git(clone, ["describe", "--tags", "--exact-match", "HEAD"]).trim();
  if (tag !== pin.tag) throw new Error(`The pinned commit is tagged ${tag}, not ${pin.tag}.`);
  const dirty = git(clone, ["status", "--porcelain"]).trim();
  if (dirty !== "") throw new Error(`The clone has uncommitted changes:\n${dirty.split("\n").slice(0, 5).join("\n")}`);
  for (const [file, wanted] of [
    [pin.lockfile.path, pin.lockfile.sha256],
    [pin.licenseFile.path, pin.licenseFile.sha256],
    [pin.noticesFile.path, pin.noticesFile.sha256],
  ]) {
    const actual = sha256File(join(clone, file));
    if (actual !== wanted) throw new Error(`${file} is ${actual}, not the pinned ${wanted}.`);
  }
  const manifest = JSON.parse(readFileSync(join(clone, "package.json"), "utf8"));
  const cli = JSON.parse(readFileSync(join(clone, "apps", "cli", "package.json"), "utf8"));
  if (manifest.version !== pin.version) throw new Error(`Upstream version is ${manifest.version}, not ${pin.version}.`);
  if (cli.version !== pin.version) throw new Error(`@deepseek-ai/dsh is ${cli.version}, not ${pin.version}.`);
  const packageManager = manifest.packageManager ?? "";
  if (packageManager !== pin.toolchain.pnpm.packageManager) {
    throw new Error(`Upstream packageManager is ${packageManager}, not ${pin.toolchain.pnpm.packageManager}.`);
  }
  const engines = manifest.engines?.node ?? "";
  if (engines !== pin.toolchain.node.engines) throw new Error(`Upstream node engines is ${engines}, not ${pin.toolchain.node.engines}.`);
  if (!satisfiesRange(pin.toolchain.node.build, engines)) {
    throw new Error(`The pinned Node build ${pin.toolchain.node.build} does not satisfy upstream engines ${engines}.`);
  }
  if (pin.patches.length > 0) {
    throw new Error(`The pin lists ${pin.patches.length} local patches; none may be applied without a documented patch script.`);
  }
  for (const patch of pin.patches) {
    if (!PATCH_FILE.test(patch?.sha256 ?? "")) throw new Error("A local patch entry has no sha256.");
  }
  const report = { clone, commit: head, tag, version: manifest.version, lockfile: pin.lockfile.sha256, patches: pin.patches.length };
  if (checkArchive) {
    const archive = archiveFingerprint(clone, pin);
    if (archive.sha256 !== pin.source.sha256 || archive.bytes !== pin.source.bytes) {
      throw new Error(`The source archive is ${archive.sha256} (${archive.bytes} bytes), not ${pin.source.sha256} (${pin.source.bytes} bytes).`);
    }
    report.sourceArchive = archive.sha256;
  }
  return report;
}

function parseArgs(argv) {
  const options = { pin: DEFAULT_PIN };
  for (let index = 0; index < argv.length; index += 1) {
    const token = argv[index];
    const value = () => {
      if (argv[index + 1] === undefined) throw new Error(`${token} needs a value.`);
      return argv[(index += 1)];
    };
    switch (token) {
      case "--source": options.source = value(); break;
      case "--pin": options.pin = value(); break;
      case "--no-archive": options.checkArchive = false; break;
      case "--json": options.json = true; break;
      default: throw new Error(`Unknown option ${token}.`);
    }
  }
  return options;
}

async function main() {
  const options = parseArgs(process.argv.slice(2));
  const { pin, active, name } = readPin(options.pin);
  const consumerLocks = verifyConsumerLocks(active, { root });
  if (!options.source) {
    console.log(`Pin is well-formed: active ${name} = ${active.tag} (${active.commit}) from ${pin.repository}.`);
    for (const [target, info] of Object.entries(consumerLocks.targets)) {
      console.log(`Consumer lock ${target}: ${info.file} ${info.sha256} (${info.bytes} bytes).`);
    }
    console.log("Pass --source <clone> to verify the commit, lockfile, notices and source archive checksums.");
    if (options.json) console.log(JSON.stringify({ active: name, consumerLocks: consumerLocks.targets }, null, 2));
    return;
  }
  const report = verifySource(resolve(options.source), active, { checkArchive: options.checkArchive !== false });
  report.consumerLocks = consumerLocks.targets;
  if (options.json) console.log(JSON.stringify(report, null, 2));
  else {
    console.log(`Pin verified against the clone: ${report.tag} = ${report.commit}.`);
    console.log(`Lockfile ${report.lockfile.slice(0, 12)}; source archive ${report.sourceArchive?.slice(0, 12) ?? "not checked"}; ${report.patches} local patches.`);
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch((error) => {
    console.error(`DeepSeek pin verification failed: ${error?.message ?? error}`);
    process.exitCode = 1;
  });
}
