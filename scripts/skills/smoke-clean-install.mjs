// Clean-install offline smoke check for a packaged `orbynd` + library bundle.
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { smokeService } from "../smoke-service.mjs";

export const MAINTAINER_LEAK_MARKERS = ["/Users/", "orbyn-references", "output/", "orbyn-engineering-wt"];

export function parseArgs(argv) {
  const out = { bin: "", bundle: "", evidence: "", readyMs: 60_000 };
  for (let i = 0; i < argv.length; i += 1) {
    const [flag, val] = [argv[i], argv[i + 1]];
    if (flag === "--bin" && val) { out.bin = resolve(val); i += 1; }
    else if (flag === "--bundle" && val) { out.bundle = resolve(val); i += 1; }
    else if (flag === "--evidence" && val) { out.evidence = resolve(val); i += 1; }
    else if (flag === "--ready-ms" && val) { out.readyMs = Number(val); i += 1; }
    else throw new Error(`Unknown or incomplete argument: ${flag}`);
  }
  if (!out.bin || !out.bundle) throw new Error("Usage: smoke-clean-install.mjs --bin <orbynd> --bundle <dir>");
  if (!Number.isFinite(out.readyMs) || out.readyMs <= 0) throw new Error("--ready-ms must be positive.");
  return out;
}

export function findMaintainerLeaks(payload) {
  const text = typeof payload === "string" ? payload : (JSON.stringify(payload) ?? "");
  return MAINTAINER_LEAK_MARKERS.filter((m) => text.includes(m));
}

export function buildCleanEnv({ homeDir, dataDir, tempDir, platform = process.platform, env = process.env }) {
  const win = platform === "win32";
  const pick = (name) => env[Object.keys(env).find((k) => k.toLowerCase() === name.toLowerCase())];
  const sysRoot = win ? pick("SystemRoot") : undefined;
  return {
    HOME: homeDir, USERPROFILE: homeDir, ORBYN_DATA_DIR: dataDir, ORBYN_OFFLINE: "1",
    TMPDIR: tempDir, TEMP: tempDir, TMP: tempDir,
    PATH: win ? (pick("PATH") ?? "") : "/usr/bin:/bin",
    ...(sysRoot ? { SystemRoot: sysRoot } : {}),
  };
}

export function validateSmokeResponses({ expectedRevision, info, workspace, skills }) {
  for (const [label, value] of Object.entries({ info, workspace, skills })) {
    const leaks = findMaintainerLeaks(value);
    if (leaks.length > 0) throw new Error(`${label} leaked maintainer paths: ${leaks.join(", ")}`);
  }
  if (!workspace?.configured || workspace?.library?.snapshot !== true) throw new Error("Expected bundled snapshot");
  if (workspace.library.revision !== expectedRevision) throw new Error("Workspace revision mismatch");
  const list = Array.isArray(skills?.skills) ? skills.skills : [];
  if (list.length === 0) throw new Error("Expected /api/skills to list at least one bundled skill.");
  if (skills.digest !== expectedRevision) throw new Error("Skills digest mismatch");
  return { revision: expectedRevision, skillsCount: list.length, snapshot: true, version: info?.version ?? null, leaksFound: 0 };
}

export async function runCleanInstallSmoke({ bin, bundle, readyMs = 60_000, extraArgs = [] }) {
  const revFile = join(bundle, "REVISION");
  if (!existsSync(join(bundle, "library.tar")) || !existsSync(revFile)) throw new Error("Bundle missing library.tar or REVISION.");
  const expectedRevision = readFileSync(revFile, "utf8").trim();
  if (!expectedRevision) throw new Error("Empty REVISION in bundle.");
  const root = mkdtempSync(join(tmpdir(), "orbyn-clean-install-"));
  const [homeDir, dataDir, tempDir] = ["home", "data", "tmp"].map((sub) => join(root, sub));
  for (const d of [homeDir, dataDir, tempDir]) mkdirSync(d, { recursive: true });
  const get = async (url, token, path) => {
    const res = await fetch(new URL(path, url), { headers: { Authorization: `Bearer ${token}` }, signal: AbortSignal.timeout(20_000) });
    if (!res.ok) throw new Error(`${path} failed with HTTP ${res.status}`);
    return res.json();
  };
  try {
    return await smokeService(bin, [...extraArgs, "serve", "--parent-stdin", "--data-dir", dataDir, "--library-bundle", bundle], dataDir, async ({ url, token }) => {
      const denied = await fetch(new URL("/api/info", url), { signal: AbortSignal.timeout(20_000) });
      if (denied.status !== 401) throw new Error(`Expected 401 on /api/info, got ${denied.status}`);
      const [info, workspace, skills] = await Promise.all(["/api/info", "/api/workspace", "/api/skills"].map((p) => get(url, token, p)));
      return validateSmokeResponses({ expectedRevision, info, workspace, skills });
    }, { readyMs, env: buildCleanEnv({ homeDir, dataDir, tempDir }) });
  } finally { rmSync(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 }); }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const opts = parseArgs(process.argv.slice(2));
  const summary = await runCleanInstallSmoke(opts);
  if (opts.evidence) { mkdirSync(dirname(opts.evidence), { recursive: true }); writeFileSync(opts.evidence, `${JSON.stringify(summary, null, 2)}\n`); }
  console.log("Clean-install smoke passed:", JSON.stringify(summary));
}
