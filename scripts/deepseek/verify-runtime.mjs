// Verifies a staged DeepSeek Harness runtime against the active pin and its own
// sha256 manifest, then optionally boots it over ACP in a clean environment.
//
// Usage:
//   node scripts/deepseek/verify-runtime.mjs --dir build/deepseek [--smoke]
//   node scripts/deepseek/verify-runtime.mjs --dir <stage> --platform win32 --arch x64 --json
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { readPin, verifyRuntimeDir } from "./lib.mjs";
import { runAcpSmoke } from "./acp-smoke.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const DEFAULT_PIN = join(root, "scripts", "deepseek-pin.json");

function parseArgs(argv) {
  const options = { pin: DEFAULT_PIN };
  for (let index = 0; index < argv.length; index += 1) {
    const token = argv[index];
    const value = () => {
      if (argv[index + 1] === undefined) throw new Error(`${token} needs a value.`);
      return argv[(index += 1)];
    };
    switch (token) {
      case "--dir": options.dir = value(); break;
      case "--pin": options.pin = value(); break;
      case "--platform": options.platform = value(); break;
      case "--arch": options.arch = value(); break;
      case "--data-dir": options.dataDir = value(); break;
      case "--smoke": options.smoke = true; break;
      case "--sessions": options.exerciseSessions = true; break;
      case "--json": options.json = true; break;
      default: throw new Error(`Unknown option ${token}.`);
    }
  }
  if (!options.dir) throw new Error("--dir is required.");
  if (options.exerciseSessions) options.smoke = true;
  return options;
}

/** Runs the staged Node executable to confirm it is the version the manifest records. */
export function checkStagedNode(nodePath, manifestNodeVersion) {
  const result = spawnSync(nodePath, ["--version"], { encoding: "utf8", timeout: 15_000, windowsHide: true });
  if (result.error) throw new Error(`The staged Node executable could not run: ${result.error.message}`);
  const actual = String(result.stdout ?? "").trim().replace(/^v/, "");
  if (result.status !== 0 || actual !== manifestNodeVersion) {
    throw new Error(`The staged Node is ${actual || `exit ${result.status}`}, not ${manifestNodeVersion}.`);
  }
  return actual;
}

/** Verifies a stage: manifest integrity, pin match, optional staged-Node check and ACP smoke. */
export async function verifyRuntime({ dir, pinPath = DEFAULT_PIN, platform = process.platform, arch = process.arch, smoke = false, exerciseSessions = false, dataDir } = {}) {
  const { pin, active, name } = readPin(pinPath);
  const stage = resolve(dir);
  const verified = verifyRuntimeDir(stage, { pin: active, pinName: name, platform, arch });
  const nodeVersion = checkStagedNode(verified.nodePath, verified.manifest.node.version);
  const report = {
    dir: stage,
    pinName: name,
    tag: active.tag,
    commit: active.commit,
    version: active.version,
    platform: verified.manifest.platform,
    arch: verified.manifest.arch,
    fileCount: verified.listed.size,
    node: nodeVersion,
    entry: verified.manifest.entry,
    productionQualified: active.productionQualified === true,
  };
  if (smoke) {
    const data = dataDir ? resolve(dataDir) : mkdtempSync(join(tmpdir(), "orbyn-dsh-verify-"));
    try {
      report.smoke = await runAcpSmoke({
        mode: "packaged-entry",
        command: verified.nodePath,
        args: [verified.entryPath, "--profile", "acp"],
        dataDir: data,
        exerciseSessions,
        timeoutMs: 60_000,
        keep: false,
      });
    } finally {
      if (!dataDir) rmSync(data, { recursive: true, force: true });
    }
  }
  return report;
}

async function main() {
  const options = parseArgs(process.argv.slice(2));
  const report = await verifyRuntime({
    dir: options.dir,
    pinPath: options.pin,
    platform: options.platform ?? process.platform,
    arch: options.arch ?? process.arch,
    smoke: options.smoke === true,
    exerciseSessions: options.exerciseSessions === true,
    dataDir: options.dataDir,
  });
  if (options.json) console.log(JSON.stringify(report, null, 2));
  else {
    console.log(`DeepSeek runtime verified: ${report.tag} (${report.commit.slice(0, 12)}) for ${report.platform}-${report.arch}, ${report.fileCount} files, Node ${report.node}.`);
    console.log(`Entry ${report.entry} in ${report.dir}.`);
    if (report.smoke) {
      const smoke = report.smoke;
      console.log(`ACP smoke passed in ${smoke.elapsedMs} ms: capabilities ${JSON.stringify(smoke.initialize.capabilities)}, sessions ${smoke.sessionList.count}, profile initialized ${smoke.profile.initialized}.`);
    }
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch((error) => {
    console.error(`DeepSeek runtime verification failed: ${error?.message ?? error}`);
    process.exitCode = 1;
  });
}
