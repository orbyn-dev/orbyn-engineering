// Builds DeepSeek Harness from the pinned upstream source and stages the runtime
// Orbyn ships: the built @deepseek-ai/dsh entry, its production dependency tree,
// the Node executable that runs it, and the notices, source manifest and package
// inventory (runtime-packages.json, the source of the runtime's CycloneDX SBOM).
//
// It follows the upstream build (pnpm install --frozen-lockfile, pnpm run
// build:official), validates pnpm dsh --profile acp from that checkout, packs the
// dsh and vendor release families, and installs the local package closure into a
// throwaway consumer with pnpm's hoisted linker. That consumer tree, pruned of
// type maps, sources and docs, becomes app/node_modules; the packaged entry is
// started by absolute path through the bundled Node in a clean environment.
// One platform per build: the closure carries the build host's native packages.
//
// Usage:
//   node scripts/deepseek/build-runtime.mjs --source-repo <clone> --out <stage-dir>
//     [--node <node-exe>] [--node-license <file>] [--pnpm <pnpm>] [--work <dir>] [--store-dir <dir>]
//     [--archive <tgz>] [--pin <file>] [--pin-name candidate] [--build-env NAME=VALUE]...
//     [--skip-install] [--skip-build] [--skip-checkout-smoke] [--skip-packaged-smoke] [--skip-sessions]
import { execFileSync, spawnSync } from "node:child_process";
import { chmodSync, cpSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, relative, resolve, sep } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { runAcpSmoke } from "./acp-smoke.mjs";
import { archiveMtime, normalizeStageTimes, writeRuntimeArchive } from "./archive.mjs";
import { consumerLockEntry, consumerTarget, normalizeConsumerLock, readConsumerLock, updatePinnedConsumerLock } from "./consumer/lock.mjs";
import { patchesDigest, readPin, satisfiesRange, sha256Bytes, sha256File, stripPnpmMetadata, verifyRuntimeDir, writeRuntimeManifest } from "./lib.mjs";
import { PACKAGES_FILE, installedPackages, runtimePackagesDoc } from "./sbom.mjs";
import { checkStagedNode } from "./verify-runtime.mjs";

const repoRoot = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const DEFAULT_PIN = join(repoRoot, "scripts", "deepseek-pin.json");
const BUILD_TIMEOUT_MS = 60 * 60_000;
const INSTALL_TIMEOUT_MS = 30 * 60_000;
const ENTRY = "app/node_modules/@deepseek-ai/dsh/lib/bin.js";
const DSH_PACKAGE = "@deepseek-ai/dsh";
const PRUNE_RULES = [
  "remove .bin folders",
  "remove *.map, *.d.ts, *.i18n.yaml, *.tsbuildinfo, README*.md and CHANGELOG*.md under app/node_modules",
  "remove src, tests and test inside @deepseek-ai/* packages, and the dsh docs folder",
];

function parseArgs(argv) {
  const options = { pin: DEFAULT_PIN, buildEnv: {} };
  for (let index = 0; index < argv.length; index += 1) {
    const token = argv[index];
    const value = () => {
      if (argv[index + 1] === undefined) throw new Error(token + " needs a value.");
      return argv[(index += 1)];
    };
    switch (token) {
      case "--source-repo": options.sourceRepo = resolve(value()); break;
      case "--out": options.out = resolve(value()); break;
      case "--node": options.node = resolve(value()); break;
      case "--node-license": options.nodeLicense = resolve(value()); break;
      case "--pnpm": options.pnpm = resolve(value()); break;
      case "--work": options.work = resolve(value()); break;
      case "--store-dir": options.storeDir = resolve(value()); break;
      case "--archive": options.archive = resolve(value()); break;
      case "--pin": options.pin = resolve(value()); break;
      case "--pin-name": options.pinName = value(); break;
      case "--build-env": { const [name, ...rest] = value().split("="); options.buildEnv[name] = rest.join("="); break; }
      case "--skip-install": options.skipInstall = true; break;
      case "--skip-build": options.skipBuild = true; break;
      case "--skip-checkout-smoke": options.skipCheckoutSmoke = true; break;
      case "--skip-packaged-smoke": options.skipPackagedSmoke = true; break;
      case "--skip-sessions": options.exerciseSessions = false; break;
      case "--update-consumer-lock": options.updateConsumerLock = true; break;
      case "--json": options.json = true; break;
      default: throw new Error("Unknown option " + token + ".");
    }
  }
  if (!options.sourceRepo) throw new Error("--source-repo <clone at the pinned commit> is required.");
  if (!options.out) throw new Error("--out <stage-dir> is required.");
  return options;
}

function capture(command, args, { cwd, env } = {}) {
  const result = spawnSync(command, args, { cwd, env, encoding: "utf8", timeout: 120_000, windowsHide: true, maxBuffer: 64 * 1024 * 1024 });
  if (result.error) throw new Error(command + " could not run: " + result.error.message);
  if (result.status !== 0) throw new Error(command + " " + args.join(" ") + " failed (" + result.status + "): " + String(result.stderr ?? "").trim());
  return String(result.stdout ?? "").trim();
}

function runStep(label, command, args, { cwd, env, timeoutMs = BUILD_TIMEOUT_MS, shell = false } = {}) {
  console.log("== " + label + ": " + command + " " + args.join(" "));
  const result = spawnSync(command, args, { cwd, env, stdio: "inherit", timeout: timeoutMs, windowsHide: true, shell });
  if (result.error) throw new Error(label + " could not run: " + result.error.message);
  if (result.status !== 0) throw new Error(label + " failed (exit " + (result.status ?? result.signal) + ").");
}

function pnpmInvocation(pnpm, args) {
  if (process.platform === "win32") return { command: "cmd.exe", args: ["/d", "/s", "/c", pnpm, ...args], shell: false };
  return { command: pnpm, args };
}

/** pnpm's version; on Windows a bare pnpm resolves through cmd.exe like it does for every install step. */
function pnpmVersionOf(pnpm) {
  if (process.platform === "win32") return capture("cmd.exe", ["/d", "/s", "/c", pnpm, "--version"]);
  return capture(pnpm, ["--version"]);
}

function tarPath() {
  return process.platform === "win32" ? join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe") : "tar";
}

function nodeVersionOf(node) {
  const text = capture(node, ["--version"]);
  const version = text.replace(/^v/, "");
  if (!/^\d+\.\d+\.\d+$/.test(version)) throw new Error(node + " reported an unreadable version: " + text);
  return version;
}

function resolveNodeLicense(options, node, active) {
  const explicit = options.nodeLicense ?? process.env.DEEPSEEK_NODE_LICENSE;
  const candidates = explicit ? [resolve(explicit)] : [join(dirname(node), "..", "LICENSE"), join(dirname(node), "LICENSE")];
  const found = candidates.find((path) => existsSync(path) && statSync(path).isFile());
  if (!found) {
    throw new Error("The Node license file was not found beside the Node executable; pass --node-license <file> (source: " + active.toolchain.node.licenseSource + ").");
  }
  const wanted = active.toolchain.node.licenseSha256;
  if (wanted && sha256File(found) !== wanted) throw new Error("The Node license file is not the pinned one (" + wanted + ").");
  return found;
}

function verifySourceHashes(dir, active) {
  for (const [file, wanted] of [
    [active.lockfile.path, active.lockfile.sha256],
    [active.licenseFile.path, active.licenseFile.sha256],
    [active.noticesFile.path, active.noticesFile.sha256],
  ]) {
    const path = join(dir, file);
    if (!existsSync(path)) throw new Error("The source is missing " + file + ".");
    const actual = sha256File(path);
    if (actual !== wanted) throw new Error(file + " is " + actual + ", not the pinned " + wanted + ".");
  }
}

function verifySource(options, active) {
  const dir = options.sourceRepo;
  if (!existsSync(join(dir, ".git"))) throw new Error(dir + " is not a git checkout at the pinned commit.");
  const head = capture("git", ["-C", dir, "rev-parse", "HEAD"]);
  if (head !== active.commit) throw new Error("The source checkout is at " + head + ", not the pinned commit " + active.commit + ".");
  const dirty = capture("git", ["-C", dir, "status", "--porcelain", "--untracked-files=no"]);
  if (dirty !== "") throw new Error("The source checkout has tracked changes:\n" + dirty.split("\n").slice(0, 5).join("\n"));
  verifySourceHashes(dir, active);
  const archive = spawnSync("git", ["-C", dir, "archive", "--format=tar.gz", "--prefix=" + active.source.archivePrefix, active.commit], {
    maxBuffer: 256 * 1024 * 1024,
    timeout: 10 * 60_000,
  });
  if (archive.error) throw new Error("git archive could not run: " + archive.error.message);
  if (archive.status !== 0) throw new Error("git archive failed: " + String(archive.stderr ?? "").trim());
  const bytes = archive.stdout.length;
  const sha256 = sha256Bytes(archive.stdout);
  if (sha256 !== active.source.sha256 || bytes !== active.source.bytes) {
    throw new Error("The source archive is " + sha256 + " (" + bytes + " bytes), not the pinned " + active.source.sha256 + " (" + active.source.bytes + " bytes).");
  }
  return dir;
}

function readPackedManifest(file) {
  const text = execFileSync(tarPath(), ["-xOzf", file, "package/package.json"], { encoding: "utf8", maxBuffer: 16 * 1024 * 1024 });
  return JSON.parse(text);
}

function supportsPlatform(manifest, field, target) {
  const values = manifest[field];
  if (values === undefined) return true;
  if (!Array.isArray(values)) throw new Error(String(manifest.name) + " has an invalid " + field);
  if (values.includes("!" + target)) return false;
  return values.length === 0 || (values.length === 1 && values[0] === "any") || values.includes(target) || values.every((value) => value.startsWith("!"));
}

/** Selects the local publish closure rooted at @deepseek-ai/dsh, including workspace peers. */
export function selectClosure(packed) {
  const selected = new Map();
  const platform = process.platform === "win32" ? "win32" : process.platform;
  const arch = process.arch === "x64" ? "x64" : process.arch;
  const visit = (name) => {
    if (selected.has(name)) return;
    const entry = packed.get(name);
    if (!entry) return;
    selected.set(name, entry);
    const manifest = entry.manifest;
    for (const section of ["dependencies", "peerDependencies"]) {
      for (const dependency of Object.keys(manifest[section] ?? {})) if (packed.has(dependency)) visit(dependency);
    }
    for (const dependency of Object.keys(manifest.optionalDependencies ?? {})) {
      const option = packed.get(dependency);
      if (option && supportsPlatform(option.manifest, "os", platform) && supportsPlatform(option.manifest, "cpu", arch)) visit(dependency);
    }
  };
  visit(DSH_PACKAGE);
  return [...selected.entries()].sort(([left], [right]) => left.localeCompare(right)).map(([name, entry]) => ({ name, ...entry }));
}

function packAndInstall(options, pnpm, active, work, sourceDir, pinnedLock) {
  const packDsh = join(work, "pack-dsh");
  const packVendor = join(work, "pack-vendor");
  for (const [family, out] of [["dsh", packDsh], ["vendor", packVendor]]) {
    rmSync(out, { recursive: true, force: true });
    const pack = pnpmInvocation(pnpm, ["exec", "tsx", "scripts/release/pack.ts", "--family", family, "--out", out]);
    runStep("pack " + family + " release family", pack.command, pack.args, { cwd: sourceDir, env: { ...process.env, CI: "1" } });
  }
  const packed = new Map();
  for (const dir of [packDsh, packVendor]) {
    for (const file of readdirSync(dir).filter((name) => name.endsWith(".tgz")).sort()) {
      const path = join(dir, file);
      const manifest = readPackedManifest(path);
      if (typeof manifest.name !== "string" || typeof manifest.version !== "string") throw new Error(path + " has no name/version.");
      packed.set(manifest.name, { path, manifest, sha256: sha256File(path) });
    }
  }
  if (!packed.has(DSH_PACKAGE)) throw new Error("The packed inputs omit " + DSH_PACKAGE + ".");
  const closure = selectClosure(packed);
  const consumer = join(work, "consumer");
  rmSync(consumer, { recursive: true, force: true });
  mkdirSync(consumer, { recursive: true });
  const dependencies = {};
  // Relative file: specifiers keep the generated package.json and pnpm lockfile free of the
  // build machine's work path, so the staged tree does not depend on where the build ran.
  for (const entry of closure) dependencies[entry.name] = "file:" + relative(consumer, entry.path).split(sep).join("/");
  writeFileSync(join(consumer, "package.json"), JSON.stringify({ name: "orbyn-dsh-runtime", private: true, version: "0.0.0", dependencies }, null, 2) + "\n");
  // The committed lock pins the whole external graph; only --update-consumer-lock resolves it afresh.
  if (!options.updateConsumerLock) writeFileSync(join(consumer, "pnpm-lock.yaml"), pinnedLock.text);
  const storeArgs = options.storeDir ? ["--store-dir", options.storeDir] : [];
  const install = pnpmInvocation(pnpm, [
    "install",
    "--ignore-scripts",
    "--config.node-linker=hoisted",
    "--config.package-import-method=copy",
    // pnpm 11 rejects frozen locks whose entries are younger than its release-age policy;
    // the committed lock already pins versions and external integrities (reviewed in the pin update).
    "--config.minimum-release-age=0",
    ...(options.updateConsumerLock ? [] : ["--frozen-lockfile"]),
    ...storeArgs,
  ]);
  runStep("install the local runtime closure", install.command, install.args, { cwd: consumer, env: { ...process.env, CI: "1" }, timeoutMs: INSTALL_TIMEOUT_MS });
  const lockfile = join(consumer, "pnpm-lock.yaml");
  let lockfileSha256 = existsSync(lockfile) ? sha256File(lockfile) : null;
  if (options.updateConsumerLock) {
    if (!lockfileSha256) throw new Error("The consumer install produced no pnpm-lock.yaml to pin.");
    const raw = readFileSync(lockfile, "utf8");
    const normalized = normalizeConsumerLock(raw);
    if (normalized !== raw) writeFileSync(lockfile, normalized);
    const nestedLock = join(consumer, "node_modules", ".pnpm", "lock.yaml");
    if (existsSync(nestedLock)) writeFileSync(nestedLock, normalized);
    lockfileSha256 = sha256Bytes(Buffer.from(normalized, "utf8"));
  } else if (lockfileSha256 !== pinnedLock.sha256) {
    throw new Error("Consumer lockfile changed during the frozen install: " + lockfileSha256 + ", expected " + pinnedLock.sha256 + " (" + pinnedLock.file + ").");
  }
  const packages = {};
  for (const entry of closure) if (entry.name.startsWith("@deepseek-ai/")) packages[entry.name] = entry.version ?? entry.manifest.version;
  return {
    consumer,
    packageCount: closure.length,
    closure: closure.map((entry) => ({ name: entry.name, version: entry.version ?? entry.manifest.version })),
    packedTarballs: packed.size,
    lockfileSha256,
    localPackages: packages,
  };
}

function walkApp(dir, visit) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name);
    const meta = lstatSync(full);
    if (meta.isSymbolicLink()) visit(full, "symlink", entry);
    else if (meta.isDirectory()) {
      visit(full, "directory", entry);
      walkApp(full, visit);
    } else if (meta.isFile()) visit(full, "file", entry);
  }
}

/** Removes developer-only files from the consumer tree and fails on any remaining symlink. */
function pruneApp(appDir) {
  const modules = join(appDir, "node_modules");
  for (const entry of readdirSync(modules, { withFileTypes: true })) {
    if (entry.isDirectory() && entry.name === ".bin") rmSync(join(modules, entry.name), { recursive: true, force: true });
  }
  const workspaceDir = join(modules, "@deepseek-ai");
  for (const entry of readdirSync(workspaceDir, { withFileTypes: true })) {
    if (!entry.isDirectory()) continue;
    for (const folder of ["src", "tests", "test"]) {
      rmSync(join(workspaceDir, entry.name, folder), { recursive: true, force: true });
    }
    if (entry.name === "dsh") rmSync(join(workspaceDir, entry.name, "docs"), { recursive: true, force: true });
    for (const nested of ["node_modules", "prebuilds", "build"]) {
      const bin = join(workspaceDir, entry.name, nested);
      if (existsSync(bin)) {
        for (const name of readdirSync(bin, { withFileTypes: true, recursive: true })) {
          if (name.isFile() && name.name === "spawn-helper") chmodSync(join(name.parentPath ?? bin, name.name), 0o755);
        }
      }
    }
  }
  const remove = [];
  walkApp(modules, (full, kind, entry) => {
    if (kind === "symlink") throw new Error("The installed runtime tree still contains a symlink at " + full + "; it must be self-contained.");
    if (kind !== "file") return;
    const name = entry.name;
    if (name.endsWith(".map") || name.endsWith(".d.ts") || name.endsWith(".i18n.yaml") || name.endsWith(".tsbuildinfo") || /^(README|CHANGELOG).*\.md$/i.test(name)) remove.push(full);
  });
  for (const path of remove) rmSync(path, { force: true });
  let files = 0;
  let bytes = 0;
  walkApp(appDir, (full, kind) => {
    if (kind === "file") { files += 1; bytes += statSync(full).size; }
  });
  return { files, bytes };
}

function runtimeNotice(active, pin, nodeVersion) {
  return [
    "# DeepSeek Harness in Orbyn Engineering",
    "",
    "Orbyn Engineering bundles DeepSeek Harness, built from upstream source at",
    pin.repository + " tag " + active.tag + " (commit " + active.commit + ").",
    "DeepSeek Harness is Copyright DeepSeek AI and licensed under the MIT License; the",
    "complete licence is in LICENSE beside this file. It is built from the pinned",
    "source without local patches. Its third-party dependencies' notices are in",
    "THIRD_PARTY_NOTICES.md; the bundled Node.js runtime's licence is in node/LICENSE.",
    "",
    "Bundled Node.js executable: Node " + nodeVersion + ".",
    "The build pin, checksums and tool versions are recorded in the repository's",
    "scripts/deepseek-pin.json and in SOURCE_MANIFEST.json beside this file.",
    "To obtain the corresponding source, check out the pinned commit above.",
    "",
  ].join("\n");
}

/** Build environment as recorded in the shipped manifests: the build host's PATH is omitted. */
function recordedEnv(buildEnv) {
  return Object.fromEntries(
    Object.entries(buildEnv).map(([name, value]) => [name, name === "PATH" ? "<build-host PATH omitted>" : value]),
  );
}

function stage(options, active, pin, sourceDir, node, nodeVersion, nodeLicense, pnpmVersion, install, buildEnv) {
  const stageDir = options.out;
  rmSync(stageDir, { recursive: true, force: true });
  const appDir = join(stageDir, "app");
  cpSync(install.consumer, appDir, { recursive: true, verbatimSymlinks: true });
  rmSync(join(appDir, "pnpm-lock.yaml"), { force: true });
  stripPnpmMetadata(appDir);
  const counts = pruneApp(appDir);
  const packages = installedPackages(join(appDir, "node_modules"));
  const sbom = runtimePackagesDoc({
    active,
    nodeVersion,
    packages,
    closure: install.closure,
    lockfileSha256: install.lockfileSha256,
  });
  if (!sbom.packages.some((pkg) => pkg.name === DSH_PACKAGE && pkg.version === active.version)) {
    throw new Error("The installed tree does not hold " + DSH_PACKAGE + " " + active.version + ".");
  }
  writeFileSync(join(stageDir, PACKAGES_FILE), JSON.stringify(sbom, null, 2) + "\n");
  const nodeDir = join(stageDir, "node", "bin");
  mkdirSync(nodeDir, { recursive: true });
  const nodeName = process.platform === "win32" ? "node.exe" : "node";
  cpSync(node, join(nodeDir, nodeName));
  if (process.platform !== "win32") chmodSync(join(nodeDir, nodeName), 0o755);
  cpSync(nodeLicense, join(stageDir, "node", "LICENSE"));
  cpSync(join(sourceDir, active.licenseFile.path), join(stageDir, "LICENSE"));
  cpSync(join(sourceDir, active.noticesFile.path), join(stageDir, "THIRD_PARTY_NOTICES.md"));
  writeFileSync(join(stageDir, "NOTICE.md"), runtimeNotice(active, pin, nodeVersion));
  const source = {
    schemaVersion: 1,
    product: "deepseek-harness",
    package: pin.package,
    repository: pin.repository,
    license: pin.license,
    pin: { name: options.pinName ?? pin.active, tag: active.tag, commit: active.commit, version: active.version },
    upstream: {
      sourceArchiveSha256: active.source.sha256,
      sourceArchiveBytes: active.source.bytes,
      lockfileSha256: active.lockfile.sha256,
      patches: active.patches,
      patchesDigest: patchesDigest(active.patches),
    },
    build: {
      script: "scripts/deepseek/build-runtime.mjs",
      commands: [
        "pnpm install --frozen-lockfile",
        "pnpm run build:official",
        "pnpm dsh --profile acp (validated from the built checkout)",
        "pnpm exec tsx scripts/release/pack.ts --family dsh|vendor",
        "pnpm install --ignore-scripts --frozen-lockfile --config.node-linker=hoisted --config.package-import-method=copy (throwaway consumer from the committed consumer lockfile)",
      ],
      tools: { node: nodeVersion, pnpm: pnpmVersion },
      env: recordedEnv(buildEnv),
      packedTarballs: install.packedTarballs,
      closurePackages: install.packageCount,
      consumerLockfileSha256: install.lockfileSha256,
      localPackages: Object.keys(install.localPackages).length,
      prune: PRUNE_RULES,
      externalDependencies: "Installed with pnpm --frozen-lockfile from the committed per-platform consumer lockfile (scripts/deepseek/locks/, pinned in scripts/deepseek-pin.json); its checksum is recorded above and external integrities are fixed in that lock.",
    },
    sbom: { file: PACKAGES_FILE, packages: sbom.count, localPackages: sbom.localCount, node: nodeVersion },
    notices: ["LICENSE (DeepSeek Harness, MIT)", "THIRD_PARTY_NOTICES.md (upstream dependencies)", "node/LICENSE (Node.js)", "NOTICE.md (Orbyn)"],
  };
  writeFileSync(join(stageDir, "SOURCE_MANIFEST.json"), JSON.stringify(source, null, 2) + "\n");
  const manifest = {
    product: "deepseek-harness",
    profile: "acp",
    platform: process.platform,
    arch: process.arch,
    upstream: {
      repository: pin.repository,
      tag: active.tag,
      commit: active.commit,
      version: active.version,
      sourceSha256: active.source.sha256,
      lockfileSha256: active.lockfile.sha256,
      patchesDigest: patchesDigest(active.patches),
    },
    entry: ENTRY,
    nodeExecutable: "node/bin/" + nodeName,
    node: { version: nodeVersion, executable: "node/bin/" + nodeName, engines: active.toolchain.node.engines },
    filesManifest: "runtime.files.sha256",
    notices: ["LICENSE", "THIRD_PARTY_NOTICES.md", "NOTICE.md", "SOURCE_MANIFEST.json", "node/LICENSE"],
    build: { source: "git-checkout", tools: { node: nodeVersion, pnpm: pnpmVersion }, env: recordedEnv(buildEnv), commands: source.build.commands },
  };
  writeRuntimeManifest(stageDir, manifest);
  // The archive and the package payload should not depend on when this build ran.
  normalizeStageTimes(stageDir, archiveMtime());
  return { manifest, entry: join(stageDir, ...ENTRY.split("/")), node: join(stageDir, "node", "bin", nodeName), files: counts.files, bytes: counts.bytes, packages: sbom.count, localPackages: sbom.localCount };
}

async function archiveStage(stageDir, archivePath) {
  mkdirSync(dirname(archivePath), { recursive: true });
  console.log("== archive runtime: deterministic ustar/gzip -> " + archivePath);
  const archived = await writeRuntimeArchive(stageDir, archivePath);
  writeFileSync(archivePath + ".sha256", archived.sha256 + "  " + archivePath.split(/[\\/]/).at(-1) + "\n");
  return archived;
}

async function main() {
  const options = parseArgs(process.argv.slice(2));
  const { pin, active } = readPin(options.pin);
  const target = consumerTarget();
  let pinnedLock = null;
  if (options.updateConsumerLock) {
    consumerLockEntry(active, target);
  } else {
    // Fail before the upstream build if the committed lock is missing, unnormalised or differs from the pin.
    pinnedLock = readConsumerLock(active, target, { root: repoRoot });
  }
  if (!satisfiesRange(process.versions.node, active.toolchain.node.engines)) {
    throw new Error("Node " + process.versions.node + " does not satisfy the pinned engines range " + active.toolchain.node.engines + ".");
  }
  const pnpm = options.pnpm ?? process.env.DEEPSEEK_PNPM ?? "pnpm";
  const pnpmVersion = pnpmVersionOf(pnpm);
  if (pnpmVersion !== active.toolchain.pnpm.build) throw new Error("pnpm is " + pnpmVersion + ", not the pinned build " + active.toolchain.pnpm.build + ".");
  const node = options.node ?? process.execPath;
  const nodeVersion = nodeVersionOf(node);
  if (!satisfiesRange(nodeVersion, active.toolchain.node.engines)) throw new Error("Node " + nodeVersion + " does not satisfy the pinned engines range.");
  if (nodeVersion !== active.toolchain.node.build) console.warn("warning: staging Node " + nodeVersion + "; the pin records build " + active.toolchain.node.build + ".");
  const nodeLicense = resolveNodeLicense(options, node, active);
  const work = options.work ?? mkdtempSync(join(tmpdir(), "orbyn-dsh-build-"));
  mkdirSync(work, { recursive: true });
  const startedAt = Date.now();
  const sourceDir = verifySource(options, active);
  const env = { ...process.env, CI: "1", ...options.buildEnv };
  const storeArgs = options.storeDir ? ["--store-dir", options.storeDir] : [];
  if (!options.skipInstall) {
    const install = pnpmInvocation(pnpm, ["install", "--frozen-lockfile", ...storeArgs]);
    runStep("install upstream dependencies", install.command, install.args, { cwd: sourceDir, env, timeoutMs: INSTALL_TIMEOUT_MS });
  }
  if (!options.skipBuild) {
    const build = pnpmInvocation(pnpm, ["run", "build:official"]);
    runStep("build upstream artifacts (official)", build.command, build.args, { cwd: sourceDir, env });
  }
  const summary = { pin: options.pinName ?? pin.active, tag: active.tag, commit: active.commit, platform: process.platform, arch: process.arch, node: nodeVersion, pnpm: pnpmVersion, out: options.out };
  if (!options.skipCheckoutSmoke) {
    const dataDir = join(work, "checkout-smoke-data");
    rmSync(dataDir, { recursive: true, force: true });
    const checkout = pnpmInvocation(pnpm, ["dsh", "--profile", "acp"]);
    console.log("== validate pnpm dsh --profile acp from the built checkout");
    summary.checkoutSmoke = await runAcpSmoke({
      mode: "checkout",
      command: checkout.command,
      args: checkout.args,
      checkout: sourceDir,
      dataDir,
      exerciseSessions: options.exerciseSessions !== false,
      timeoutMs: 120_000,
    });
  }
  const install = packAndInstall(options, pnpm, active, work, sourceDir, pinnedLock);
  summary.packageCount = install.packageCount;
  summary.closurePackages = install.closure.length;
  summary.consumerLock = { target, file: pinnedLock?.file ?? active.consumerLocks[target].file, sha256: install.lockfileSha256 };
  if (options.updateConsumerLock) {
    summary.consumerLockUpdate = updatePinnedConsumerLock(options.pin, target, readFileSync(join(install.consumer, "pnpm-lock.yaml"), "utf8"), { root: repoRoot });
  }
  const staged = stage(options, active, pin, sourceDir, node, nodeVersion, nodeLicense, pnpmVersion, install, options.buildEnv);
  checkStagedNode(staged.node, staged.manifest.node.version);
  const verified = verifyRuntimeDir(options.out, { pin: active, pinName: options.pinName ?? pin.active, platform: process.platform, arch: process.arch });
  summary.fileCount = verified.listed.size;
  summary.stagedBytes = staged.bytes;
  summary.packages = staged.packages;
  summary.localPackages = staged.localPackages;
  summary.entry = staged.manifest.entry;
  if (!options.skipPackagedSmoke) {
    const dataDir = join(work, "packaged-smoke-data");
    rmSync(dataDir, { recursive: true, force: true });
    console.log("== validate the staged entry by absolute path in a clean environment");
    summary.packagedSmoke = await runAcpSmoke({
      mode: "packaged-entry",
      command: staged.node,
      args: [staged.entry, "--profile", "acp"],
      dataDir,
      exerciseSessions: options.exerciseSessions !== false,
      timeoutMs: 120_000,
    });
  }
  if (options.archive) summary.artifact = await archiveStage(options.out, options.archive);
  summary.elapsedMs = Date.now() - startedAt;
  if (options.json) console.log(JSON.stringify(summary, null, 2));
  else {
    console.log("Staged DeepSeek Harness " + active.tag + " for " + process.platform + "-" + process.arch + ": " + summary.fileCount + " files (" + Math.round(staged.bytes / 1048576) + " MiB), Node " + nodeVersion + ", entry " + summary.entry + ".");
    if (summary.consumerLock) console.log("Consumer lock " + summary.consumerLock.target + " " + summary.consumerLock.file + " " + summary.consumerLock.sha256 + ".");
    if (summary.consumerLockUpdate) console.log("Updated pinned consumer lock " + summary.consumerLockUpdate.file + " (" + summary.consumerLockUpdate.sha256 + ").");
    if (summary.artifact) console.log("Artifact " + summary.artifact.archive + " (" + summary.artifact.bytes + " bytes, sha256 " + summary.artifact.sha256 + ").");
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch((error) => {
    console.error("DeepSeek runtime build failed: " + (error?.message ?? error));
    if (error?.report) console.error(JSON.stringify(error.report, null, 2));
    process.exitCode = 1;
  });
}
