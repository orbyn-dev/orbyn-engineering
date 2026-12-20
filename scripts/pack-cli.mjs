// Packs the `orbyn` command for install.sh and install.ps1: `orbyn`, `orbynd`, the UI and
// the library snapshot in one folder, as `orbyn` expects them beside itself, plus a
// .sha256 the installers check. Run after prepare-bundle.
// Usage: node scripts/pack-cli.mjs <target> <out-dir>
import { cpSync, existsSync, lstatSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { writeRuntimeArchive } from "./release/archive.mjs";

export async function packCli({ target, binaries, build, out }) {
  const index = lstatSync(join(build, "ui", "index.html"), { throwIfNoEntry: false });
  if (!index?.isFile() || !index.size) throw new Error("CLI package requires a nonempty ui/index.html.");
  const suffix = target.includes("windows") ? ".exe" : "";
  const stage = mkdtempSync(join(tmpdir(), "orbyn-cli-"));
  try {
    for (const program of ["orbyn", "orbynd"]) {
      cpSync(join(binaries, `${program}${suffix}`), join(stage, `${program}${suffix}`));
    }
    cpSync(join(build, "ui"), join(stage, "ui"), { recursive: true });
    const library = join(build, "library");
    if (existsSync(library)) cpSync(library, join(stage, "library"), { recursive: true });
    mkdirSync(out, { recursive: true });
    const archive = join(out, `orbyn-cli-${target}.tar.gz`);
    // tar -czf records mtimes, readdir order and the gzip header time; use the deterministic
    // ustar+gzip writer the release already uses, so two runs stage the same bytes.
    const { sha256 } = await writeRuntimeArchive(stage, archive);
    writeFileSync(`${archive}.sha256`, `${sha256}  ${basename(archive)}\n`);
    return archive;
  } finally {
    rmSync(stage, { recursive: true, force: true });
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [target, out] = process.argv.slice(2);
  if (!target || !out) throw new Error("Usage: pack-cli.mjs <target> <out-dir>");
  const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
  console.log(
    await packCli({
      target,
      binaries: join(root, "target", target, "release"),
      build: join(root, "build"),
      out: resolve(out),
    }),
  );
}
