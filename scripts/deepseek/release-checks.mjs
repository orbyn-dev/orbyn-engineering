// Release checks for the bundled DeepSeek Harness runtime. They run on a real
// staged runtime (or one inside a packaged app's resources) and record what was
// proven on this host; checks that need a service build, a second app revision or
// an authenticated account are not claimed here.
//
// Usage:
//   node scripts/deepseek/release-checks.mjs --runtime <stage-dir> [--label remote-verified|local-verified] [--json]
//   node scripts/deepseek/release-checks.mjs --app <Orbyn.app> [--label local-verified]
//
// Checks:
//   integrity           the stage matches the active pin and its sha256 manifest, and its Node runs
//   runtime-sbom        runtime-packages.json lists the installed closure with licenses and a valid CycloneDX inventory
//   clean-environment   the packaged entry starts and initializes the ACP profile offline with an
//                       isolated HOME and a PATH holding no DeepSeek, Node, npm, pnpm or Git
//   conflicting-dsh     a working dsh on PATH is ignored and never executed
//   repair-signal       an altered or missing staged file fails verification (the service maps
//                       this to Repair Orbyn; covered by the Rust integration tests)
//   profile-preserved   a user overlay and saved session survive a second runtime start
import { spawnSync } from "node:child_process";
import { chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { readPin, verifyRuntimeDir } from "./lib.mjs";
import { runAcpSmoke } from "./acp-smoke.mjs";
import { inventory, runtimePackages } from "../release-evidence.mjs";
import { PACKAGES_FILE } from "./sbom.mjs";
import { checkStagedNode } from "./verify-runtime.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const DEFAULT_PIN = join(root, "scripts", "deepseek-pin.json");

function parseArgs(argv) {
  const options = { pin: DEFAULT_PIN, label: "unlabeled" };
  for (let index = 0; index < argv.length; index += 1) {
    const token = argv[index];
    const value = () => {
      if (argv[index + 1] === undefined) throw new Error(token + " needs a value.");
      return argv[(index += 1)];
    };
    switch (token) {
      case "--runtime": options.runtime = resolve(value()); break;
      case "--app": options.app = resolve(value()); break;
      case "--pin": options.pin = resolve(value()); break;
      case "--work": options.work = resolve(value()); break;
      case "--label": options.label = value(); break;
      case "--require-production": options.requireProduction = true; break;
      case "--json": options.json = true; break;
      default: throw new Error("Unknown option " + token + ".");
    }
  }
  if (!options.runtime && !options.app) throw new Error("Give --runtime <stage-dir> or --app <Orbyn.app>.");
  return options;
}

function runtimeFromApp(app) {
  const candidates = [
    join(app, "Contents", "Resources", "deepseek"),
    join(app, "Resources", "deepseek"),
    join(app, "deepseek"),
  ];
  const found = candidates.find((candidate) => existsSync(join(candidate, "runtime.json")));
  if (!found) throw new Error("No bundled DeepSeek runtime was found in " + app + ".");
  return found;
}

function conflictDir(work) {
  const dir = join(work, "conflict-bin");
  rmSync(dir, { recursive: true, force: true });
  mkdirSync(dir, { recursive: true });
  const marker = join(work, "conflicting-dsh-ran.txt");
  if (process.platform === "win32") {
    writeFileSync(join(dir, "dsh.cmd"), "@echo off\r\necho ran>\"%CONFLICT_MARKER%\"\r\nexit /b 99\r\n");
  } else {
    const path = join(dir, "dsh");
    writeFileSync(path, "#!/bin/sh\necho ran > '" + marker + "'\nexit 99\n");
    chmodSync(path, 0o755);
  }
  const names = readdirSync(dir);
  const tools = ["node", "node.exe", "npm", "npm.cmd", "pnpm", "pnpm.cmd", "git", "git.exe"];
  const otherTools = tools.filter((name) => names.includes(name));
  return { dir, marker, names, otherTools };
}

function runConflictScript(conflict, work) {
  if (process.platform === "win32") {
    spawnSync("cmd.exe", ["/d", "/s", "/c", join(conflict.dir, "dsh.cmd")], { env: { ...process.env, CONFLICT_MARKER: conflict.marker }, windowsHide: true });
  } else {
    spawnSync(join(conflict.dir, "dsh"), [], { windowsHide: true });
  }
  const ran = existsSync(conflict.marker);
  rmSync(conflict.marker, { force: true });
  return ran;
}

/** Runs every check against a staged runtime directory. */
export async function runReleaseChecks(options) {
  const { pin, active, name } = readPin(options.pin);
  if (options.requireProduction && !active.productionQualified) {
    throw new Error("No production-qualified DeepSeek Harness pin: the active pin " + name + " is a release candidate.");
  }
  const runtime = options.runtime ?? runtimeFromApp(options.app);
  const work = options.work ?? mkdtempSync(join(tmpdir(), "orbyn-dsh-release-"));
  mkdirSync(work, { recursive: true });
  const checks = [];
  const record = (id, result, evidence, note) => checks.push({ id, result, evidence, note: note ?? null, label: options.label });
  const run = async (id, body) => {
    try {
      const evidence = await body();
      record(id, "passed", evidence);
    } catch (error) {
      record(id, "failed", String(error?.message ?? error));
    }
  };

  let verified = null;
  let sbom = null;
  await run("integrity", async () => {
    verified = verifyRuntimeDir(runtime, { pin: active, pinName: name, platform: process.platform, arch: process.arch });
    const node = checkStagedNode(verified.nodePath, verified.manifest.node.version);
    return {
      dir: runtime,
      pin: name,
      tag: active.tag,
      commit: active.commit,
      platform: verified.manifest.platform,
      arch: verified.manifest.arch,
      files: verified.listed.size,
      node,
      entry: verified.manifest.entry,
      filesManifest: verified.manifest.filesManifest,
    };
  });

  await run("runtime-sbom", async () => {
    const file = join(runtime, PACKAGES_FILE);
    if (!existsSync(file)) throw new Error("The staged runtime has no " + PACKAGES_FILE + ".");
    const text = readFileSync(file, "utf8");
    const doc = JSON.parse(text);
    const source = JSON.parse(readFileSync(join(runtime, "SOURCE_MANIFEST.json"), "utf8"));
    const parsed = runtimePackages(text);
    if (doc.upstream?.commit !== active.commit || doc.upstream?.version !== active.version) {
      throw new Error("The package list is for " + doc.upstream?.version + " (" + doc.upstream?.commit + "), not the pinned " + active.version + " (" + active.commit + ").");
    }
    if (doc.node?.version !== verified.manifest.node.version) {
      throw new Error("The package list names Node " + doc.node?.version + ", not the staged " + verified.manifest.node.version + ".");
    }
    const expectedLocal = source.build?.closurePackages;
    if (typeof expectedLocal !== "number" || expectedLocal === 0) throw new Error("SOURCE_MANIFEST.json records no local closure package count.");
    if (doc.closure?.localPackages !== expectedLocal || parsed.localCount !== expectedLocal) {
      throw new Error("The package list records " + doc.closure?.localPackages + " local closure packages, not the " + expectedLocal + " the build packed.");
    }
    if (doc.count !== parsed.packages.length || source.sbom?.packages !== parsed.packages.length) {
      throw new Error("The package list count disagrees with its own entries or SOURCE_MANIFEST.json.");
    }
    const deepseek = parsed.packages.find((pkg) => pkg.name === "@deepseek-ai/dsh");
    if (!deepseek || deepseek.version !== active.version || !doc.packages.find((pkg) => pkg.name === "@deepseek-ai/dsh")?.local) {
      throw new Error("The package list does not name the local @deepseek-ai/dsh " + active.version + ".");
    }
    const bom = inventory([{ file: PACKAGES_FILE, packages: [...parsed.packages, parsed.node] }]);
    if (bom.components.length !== parsed.packages.length + 1) {
      throw new Error("The CycloneDX inventory holds " + bom.components.length + " components, not the " + (parsed.packages.length + 1) + " the list names.");
    }
    const unlicensed = parsed.packages.filter((pkg) => !pkg.license).map((pkg) => pkg.name);
    sbom = {
      file: PACKAGES_FILE,
      packages: parsed.packages.length,
      localPackages: parsed.localCount,
      node: parsed.node.version,
      cyclonedxComponents: bom.components.length,
      licenses: [...new Set(parsed.packages.map((pkg) => pkg.license).filter(Boolean))].sort(),
      unlicensed,
      upstream: parsed.upstream,
      note: "inventory from the installed consumer tree (resolved by the consumer lockfile); no optional/peer package outside the tree is claimed",
    };
    return sbom;
  });

  await run("clean-environment", async () => {
    const dataDir = join(work, "clean-data");
    rmSync(dataDir, { recursive: true, force: true });
    const project = join(work, "clean-project");
    mkdirSync(project, { recursive: true });
    const report = await runAcpSmoke({
      mode: "packaged-entry",
      command: verified.nodePath,
      args: [verified.entryPath, "--profile", "acp"],
      dataDir,
      cwd: project,
      exerciseSessions: true,
      timeoutMs: 120_000,
    });
    const pathEntries = report.cleanEnvironment.PATH.split(delimiter).filter(Boolean);
    const external = pathEntries.filter((entry) => ["node", "node.exe", "npm", "npm.cmd", "pnpm", "pnpm.cmd", "git", "git.exe", "dsh", "dsh.exe"].some((tool) => existsSync(join(entry, tool))));
    if (external.length > 0) throw new Error("The clean PATH still holds external tools: " + external.join(", "));
    if (!report.profile.initialized) throw new Error("The ACP profile was not initialized offline.");
    if (report.initialize.capabilities.resume !== true || report.initialize.capabilities.list !== true || report.initialize.capabilities.close !== true) {
      throw new Error("ACP did not advertise list, resume and close.");
    }
    return {
      commands: [verified.nodePath, verified.entryPath, "--profile", "acp"],
      protocolVersion: report.initialize.protocolVersion,
      capabilities: report.initialize.capabilities,
      sessionLifecycle: {
        created: Boolean(report.sessionNew?.sessionId),
        configOptions: report.sessionNew?.configOptions ?? [],
        listedAfterClose: (report.sessionListAfterClose ?? []).length,
        resumed: report.sessionResume?.sessionId === report.sessionNew?.sessionId,
      },
      profileInitializedOffline: report.profile.initialized,
      pathEntries,
      authenticatedModelTurn: false,
      note: "offline runtime initialization only; no model turn and no credits spent",
      elapsedMs: report.elapsedMs,
    };
  });

  await run("conflicting-dsh", async () => {
    const conflict = conflictDir(work);
    if (conflict.otherTools.length > 0) throw new Error("The conflict PATH unexpectedly holds: " + conflict.otherTools.join(", "));
    if (!runConflictScript(conflict, work)) throw new Error("The conflicting dsh script did not run when invoked directly; the check cannot prove it was ignored.");
    const dataDir = join(work, "conflict-data");
    rmSync(dataDir, { recursive: true, force: true });
    const report = await runAcpSmoke({
      mode: "packaged-entry",
      command: verified.nodePath,
      args: [verified.entryPath, "--profile", "acp"],
      dataDir,
      pathEntries: [conflict.dir],
      timeoutMs: 120_000,
    });
    if (existsSync(conflict.marker)) throw new Error("The conflicting dsh on PATH was executed.");
    return {
      conflictingDshOnPath: conflict.dir,
      pathTools: conflict.names,
      externalRuntimeExecuted: false,
      protocolVersion: report.initialize.protocolVersion,
      capabilities: report.initialize.capabilities,
      elapsedMs: report.elapsedMs,
    };
  });

  await run("repair-signal", async () => {
    // Alter one small staged file in place and restore it exactly before returning.
    const target = join(runtime, "NOTICE.md");
    const original = readFileSync(target);
    const evidence = { alteredFile: "NOTICE.md", missingFile: "node/LICENSE" };
    try {
      writeFileSync(target, Buffer.concat([original, Buffer.from("tampered\n")]));
      let altered = null;
      try {
        verifyRuntimeDir(runtime, { pin: active, pinName: name, platform: process.platform, arch: process.arch });
      } catch (error) {
        altered = String(error?.message ?? error);
      }
      if (!altered || !/altered|damaged/.test(altered)) throw new Error("Altering NOTICE.md did not fail verification.");
      evidence.alteredRejected = altered;
    } finally {
      writeFileSync(target, original);
      verifyRuntimeDir(runtime, { pin: active, pinName: name, platform: process.platform, arch: process.arch });
    }
    const missingPath = join(runtime, "node", "LICENSE");
    const missingBytes = readFileSync(missingPath);
    try {
      rmSync(missingPath);
      let missing = null;
      try {
        verifyRuntimeDir(runtime, { pin: active, pinName: name, platform: process.platform, arch: process.arch });
      } catch (error) {
        missing = String(error?.message ?? error);
      }
      if (!missing || !/missing|not a regular file/.test(missing)) throw new Error("Removing node/LICENSE did not fail verification.");
      evidence.missingRejected = missing;
    } finally {
      writeFileSync(missingPath, missingBytes);
      verifyRuntimeDir(runtime, { pin: active, pinName: name, platform: process.platform, arch: process.arch });
    }
    evidence.restored = true;
    evidence.serviceRepairMessage = "Orbyn's bundled DeepSeek runtime is damaged (...). Repair Orbyn to restore it.";
    evidence.note = "the service-level Repair Orbyn status is covered by cargo tests (agents::deepseek and engine_deepseek_modes)";
    return evidence;
  });

  await run("profile-preserved", async () => {
    const dataDir = join(work, "profile-data");
    rmSync(dataDir, { recursive: true, force: true });
    const project = join(work, "profile-project");
    mkdirSync(project, { recursive: true });
    const home = join(dataDir, "deepseek", "dsh-home");
    const profile = join(home, "profiles", "acp");
    mkdirSync(profile, { recursive: true });
    const overlay = "# Orbyn release check overlay\n- id: release-check-plugin\n  disabled: true\n";
    const manifest = JSON.stringify({ name: "dsh-profile-acp", private: true, dependencies: {}, dsh: { profile: { bundles: ["@deepseek-ai/dsh-base", "@deepseek-ai/dsh-acp-app"] } } }, null, 2) + "\n";
    writeFileSync(join(profile, "package.json"), manifest);
    writeFileSync(join(profile, "cordis.patch.yml"), overlay);
    const first = await runAcpSmoke({
      mode: "packaged-entry",
      command: verified.nodePath,
      args: [verified.entryPath, "--profile", "acp"],
      dataDir,
      cwd: project,
      exerciseSessions: true,
      timeoutMs: 120_000,
    });
    const overlayAfterFirst = readFileSync(join(profile, "cordis.patch.yml"), "utf8");
    if (overlayAfterFirst !== overlay) throw new Error("The user overlay cordis.patch.yml was changed by startup.");
    const second = await runAcpSmoke({
      mode: "packaged-entry",
      command: verified.nodePath,
      args: [verified.entryPath, "--profile", "acp"],
      dataDir,
      cwd: project,
      exerciseSessions: true,
      timeoutMs: 120_000,
    });
    const overlayAfterSecond = readFileSync(join(profile, "cordis.patch.yml"), "utf8");
    if (overlayAfterSecond !== overlay) throw new Error("The user overlay was changed by a second start.");
    const listed = second.sessionListAfterClose ?? [];
    const firstSession = first.sessionNew?.sessionId ?? "";
    if (!listed.includes(firstSession)) {
      throw new Error("The saved session from the first start was not listed after the second start.");
    }
    const persisted = readdirSync(join(home, "sessions"), { recursive: true }).length;
    return {
      overlayPreserved: true,
      firstSessionId: firstSession,
      secondRunListedFirstSession: true,
      secondRunSessionListCount: listed.length,
      sessionFilesPresent: persisted > 0,
      profileFiles: readdirSync(profile).sort(),
      note: "real runtime: user overlay and saved session survive a restart; pre-upgrade snapshot/rollback is covered by the synthetic-pin Rust tests",
    };
  });

  const failed = checks.filter((check) => check.result !== "passed");
  const report = {
    runtime,
    label: options.label,
    pin: { name, tag: active.tag, commit: active.commit, version: active.version, productionQualified: active.productionQualified === true },
    node: verified ? verified.manifest.node.version : null,
    sbom,
    checks,
    passed: failed.length === 0,
    checkedAt: new Date().toISOString(),
  };
  if (!options.work) rmSync(work, { recursive: true, force: true });
  return report;
}

async function main() {
  const options = parseArgs(process.argv.slice(2));
  const report = await runReleaseChecks(options);
  if (options.json) console.log(JSON.stringify(report, null, 2));
  else {
    console.log("DeepSeek runtime release checks (" + report.label + ") for " + report.pin.tag + " on " + report.runtime + ":");
    for (const check of report.checks) console.log((check.result === "passed" ? "PASS " : "FAIL ") + check.id + (check.note ? " - " + check.note : ""));
    console.log(report.passed ? "All checks passed." : "Some checks failed.");
  }
  if (!report.passed) process.exitCode = 1;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch((error) => {
    console.error("DeepSeek release checks failed: " + (error?.message ?? error));
    process.exitCode = 1;
  });
}
