// Scans the release installers themselves and records what the scan proved. A
// missing scanner skips the scan with a reason; it never turns an unscanned
// installer into a clean one.
// Usage: node scripts/installer-scan.mjs <out-dir> <installer>...
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { accessSync, constants, mkdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { basename, delimiter, extname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const NO_SCANNER =
  "No scanner is installed (set ORBYN_SBOM_SCANNER or install syft); this installer's contents were not scanned.";
const FAILED_SCAN = "The scanner failed; this installer's contents were not scanned.";
const EMPTY_SCAN = "The scan listed nothing.";
const SCAN_TIMEOUT_MS = 10 * 60 * 1000;

/** The chosen scanner, or null. `which` is injected so tests never touch PATH. */
export function findScanner(env, which) {
  const chosen = env.ORBYN_SBOM_SCANNER?.trim();
  if (chosen) return chosen;
  return which("syft") || null;
}

/**
 * syft's argv, always an array. A program named by ORBYN_SBOM_SCANNER gets the
 * same argv: it must understand syft's interface, and it is never run through a
 * shell.
 */
export function scannerArgs(program, file) {
  return ["scan", `file:${file}`, "-o", "cyclonedx-json"];
}

/** Turns one spawnSync result into the evidence entry's status and count. */
export function classify({ scanner, result }) {
  if (!scanner) return { status: "skipped", reason: NO_SCANNER, components: 0 };
  if (!result || result.error || result.status !== 0) {
    return { status: "incomplete", reason: FAILED_SCAN, components: 0 };
  }
  let bom;
  try {
    bom = JSON.parse(result.stdout);
  } catch {
    bom = null;
  }
  const components = Array.isArray(bom?.components) ? bom.components.length : 0;
  if (components === 0) return { status: "incomplete", reason: EMPTY_SCAN, components: 0 };
  return { status: "scanned", reason: `The scan listed ${components} components.`, components };
}

/** Finds an executable file on PATH without running a shell or a `which` command. */
function whichOnPath(program) {
  const env = process.env;
  const pathKey = Object.keys(env).find((key) => key.toUpperCase() === "PATH") ?? "PATH";
  const directories = (env[pathKey] ?? "").split(delimiter).filter(Boolean);
  const extensions = (env.PATHEXT ?? ".COM;.EXE;.BAT;.CMD").split(";").filter(Boolean);
  const names =
    process.platform === "win32" && !extname(program)
      ? [program, ...extensions.map((extension) => `${program}${extension.toLowerCase()}`)]
      : [program];
  for (const directory of directories) {
    for (const name of names) {
      const candidate = resolve(directory.replace(/^"|"$/g, ""), name);
      try {
        if (!statSync(candidate).isFile()) continue;
        if (process.platform !== "win32") accessSync(candidate, constants.X_OK);
        return candidate;
      } catch {
        // Not here; keep looking.
      }
    }
  }
  return null;
}

function runScanner(program, file) {
  try {
    return spawnSync(program, scannerArgs(program, file), {
      encoding: "utf8",
      timeout: SCAN_TIMEOUT_MS,
      maxBuffer: 64 * 1024 * 1024,
      stdio: ["ignore", "pipe", "ignore"],
      windowsHide: true,
    });
  } catch (error) {
    return { error };
  }
}

function main() {
  const [out, ...installers] = process.argv.slice(2);
  if (!out || installers.length === 0) {
    console.error("Usage: node scripts/installer-scan.mjs <out-dir> <installer>...");
    return 1;
  }
  for (const installer of installers) {
    let stats;
    try {
      stats = statSync(installer);
    } catch {
      stats = null;
    }
    if (!stats?.isFile()) {
      console.error(`Missing installer: ${basename(installer)}`);
      return 1;
    }
  }

  mkdirSync(out, { recursive: true });
  const scanner = findScanner(process.env, whichOnPath);
  const entries = [];
  for (const installer of installers) {
    const file = basename(installer);
    const sha256 = createHash("sha256").update(readFileSync(installer)).digest("hex");
    const result = scanner ? runScanner(scanner, installer) : null;
    const verdict = classify({ scanner, result });
    entries.push({ file, sha256, ...verdict });
    if (verdict.status === "scanned") {
      const bom = result.stdout.endsWith("\n") ? result.stdout : `${result.stdout}\n`;
      writeFileSync(join(out, `${file}.cdx.json`), bom);
    }
  }
  writeFileSync(join(out, "installer-scan.json"), `${JSON.stringify(entries, null, 2)}\n`);

  const count = (status) => entries.filter((entry) => entry.status === status).length;
  const summary = `${count("scanned")} scanned, ${count("skipped")} skipped, ${count("incomplete")} incomplete`;
  console.log(count("scanned") === entries.length ? `Installer scan: ${summary}.` : `INCOMPLETE: ${summary}.`);
  return 0;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) process.exitCode = main();
