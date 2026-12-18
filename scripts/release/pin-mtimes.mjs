// Pins the mtimes of files and directories in a tree to SOURCE_DATE_EPOCH (default 0).
// Used before packaging a signed .app: DMG/updater archives embed on-disk mtimes, and the
// release workflow must not let the build clock change artifact bytes. Symlinks are
// skipped: touching them would follow a link such as the DMG's /Applications shortcut.
import { lstatSync, readdirSync, utimesSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export function pinMtimes(root, mtime) {
  if (!Number.isInteger(mtime) || mtime < 0) throw new Error("The pin mtime must be a non-negative integer.");
  const visit = (dir) => {
    for (const name of readdirSync(dir)) {
      const full = join(dir, name);
      const meta = lstatSync(full);
      if (meta.isSymbolicLink()) continue;
      if (meta.isDirectory()) visit(full);
      utimesSync(full, mtime, mtime);
    }
  };
  visit(root);
  utimesSync(root, mtime, mtime);
}

function epoch(env = process.env) {
  const raw = env.SOURCE_DATE_EPOCH;
  if (raw === undefined || raw === "") return 0;
  if (!/^\d+$/.test(raw)) throw new Error("SOURCE_DATE_EPOCH must be a non-negative integer number of seconds.");
  const value = Number(raw);
  if (!Number.isSafeInteger(value)) throw new Error("SOURCE_DATE_EPOCH is too large.");
  return value;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [root, rawMtime] = process.argv.slice(2);
  if (!root) throw new Error("Usage: pin-mtimes.mjs <dir> [epoch]");
  const mtime = rawMtime === undefined ? epoch() : Number(rawMtime);
  pinMtimes(resolve(root), mtime);
}
