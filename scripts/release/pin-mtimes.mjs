// Pins the mtimes of files and directories in a tree to SOURCE_DATE_EPOCH (default 0).
// Used before packaging a signed .app: DMG/updater archives embed on-disk mtimes, and the
// release workflow must not let the build clock change artifact bytes. Symlinks are
// skipped: touching them would follow a link such as the DMG's /Applications shortcut.
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { archiveMtime, normalizeStageTimes } from "./archive.mjs";

export function pinMtimes(root, mtime) {
  normalizeStageTimes(root, mtime, { skipSymlinks: true });
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [root, rawMtime] = process.argv.slice(2);
  if (!root) throw new Error("Usage: pin-mtimes.mjs <dir> [epoch]");
  const mtime = rawMtime === undefined ? archiveMtime() : Number(rawMtime);
  pinMtimes(resolve(root), mtime);
}
