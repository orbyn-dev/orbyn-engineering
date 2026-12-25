// Deterministic runtime and CLI archives.
//
// Release archives are hashed and shipped as evidence, so the same inputs must produce
// the same bytes. "tar -czf" cannot promise that: bsdtar records each file's mtime,
// readdir order and the gzip header time (and the GNU flags that normalise those are
// not in the bsdtar shipped with macOS or Windows). This writer emits a ustar stream
// with sorted entries, fixed ownership/mode/mtime and a fixed gzip header instead,
// using only Node's own APIs so it runs on every release runner.
//
// Set SOURCE_DATE_EPOCH to choose the recorded time; it defaults to 0 (the epoch).
import { createHash } from "node:crypto";
import { closeSync, createReadStream, createWriteStream, lstatSync, mkdirSync, openSync, readFileSync, readSync, readdirSync, renameSync, rmSync, statSync, utimesSync, writeSync } from "node:fs";
import { dirname, join } from "node:path";
import { Readable } from "node:stream";
import { pipeline } from "node:stream/promises";
import { createGzip } from "node:zlib";

const BLOCK = 512;
const RECORD = 10240;
// gzip header: deflate, no flags, mtime 0, max-compression XFL, Unix OS byte.
const GZIP_HEADER = Buffer.from([0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x03]);
const IGNORED_NAMES = new Set([".DS_Store", "Thumbs.db", "desktop.ini"]);

function sha256File(path) {
  return createHash("sha256").update(readFileSync(path)).digest("hex");
}

/** The fixed mtime for archive entries and staged files: SOURCE_DATE_EPOCH, or 0. */
export function archiveMtime(env = process.env) {
  const raw = env.SOURCE_DATE_EPOCH;
  if (raw === undefined || raw === "") return 0;
  if (!/^\d+$/.test(raw)) throw new Error("SOURCE_DATE_EPOCH must be a non-negative integer number of seconds.");
  const value = Number(raw);
  if (!Number.isSafeInteger(value)) throw new Error("SOURCE_DATE_EPOCH is too large.");
  return value;
}

/** Whether an entry name sorts before another by UTF-8 bytes, independent of locale. */
function byteOrder(left, right) {
  return Buffer.compare(Buffer.from(left, "utf8"), Buffer.from(right, "utf8"));
}

/** Walks the stage depth-first in byte order; rejects symlinks and special files. */
function collectEntries(stageDir) {
  const entries = [{ rel: ".", full: stageDir, dir: true, mode: 0o755, size: 0 }];
  const visit = (dir, prefix) => {
    const children = readdirSync(dir, { withFileTypes: true })
      .filter((entry) => !IGNORED_NAMES.has(entry.name))
      .sort((left, right) => byteOrder(left.name, right.name));
    for (const child of children) {
      const full = join(dir, child.name);
      const rel = prefix ? prefix + "/" + child.name : child.name;
      const meta = lstatSync(full);
      if (meta.isSymbolicLink()) throw new Error("Cannot archive a symlink at " + rel + ".");
      if (meta.isDirectory()) {
        entries.push({ rel, full, dir: true, mode: 0o755, size: 0 });
        visit(full, rel);
      } else if (meta.isFile()) {
        entries.push({ rel, full, dir: false, mode: meta.mode, size: meta.size });
      } else {
        throw new Error("Cannot archive a special file at " + rel + ".");
      }
    }
  };
  visit(stageDir, "");
  return entries;
}

/** Normalizes every staged file and directory mtime to the archive's fixed time. */
export function normalizeStageTimes(stageDir, mtime, { skipSymlinks = false } = {}) {
  if (!Number.isInteger(mtime) || mtime < 0) throw new Error("The stage mtime must be a non-negative integer.");
  const visit = (dir) => {
    for (const child of readdirSync(dir, { withFileTypes: true })) {
      const full = join(dir, child.name);
      const meta = lstatSync(full);
      if (meta.isSymbolicLink()) {
        if (skipSymlinks) continue;
        throw new Error("Cannot normalize a symlink at " + full + ".");
      }
      if (meta.isDirectory()) visit(full);
      utimesSync(full, mtime, mtime);
    }
  };
  visit(stageDir);
  utimesSync(stageDir, mtime, mtime);
}

function writeOctal(buffer, offset, length, value) {
  const text = Math.trunc(value).toString(8).padStart(length - 1, "0");
  if (text.length > length - 1) throw new Error("Tar field overflow for " + value + ".");
  buffer.write(text, offset, length - 1, "ascii");
  buffer[offset + length - 1] = 0;
}

function tarHeader({ name, prefix = "", mode, size, mtime, type }) {
  if (Buffer.byteLength(name, "utf8") > 100) throw new Error("Tar entry name is too long: " + name);
  if (Buffer.byteLength(prefix, "utf8") > 155) throw new Error("Tar entry prefix is too long: " + prefix);
  const buffer = Buffer.alloc(BLOCK);
  buffer.write(name, 0, 100, "utf8");
  writeOctal(buffer, 100, 8, mode);
  writeOctal(buffer, 108, 8, 0);
  writeOctal(buffer, 116, 8, 0);
  writeOctal(buffer, 124, 12, size);
  writeOctal(buffer, 136, 12, mtime);
  buffer.fill(0x20, 148, 156);
  buffer.write(type, 156, 1, "ascii");
  buffer.write("ustar\0", 257, 6, "binary");
  buffer.write("00", 263, 2, "ascii");
  buffer.write("0000000\0", 329, 8, "binary");
  buffer.write("0000000\0", 337, 8, "binary");
  buffer.write(prefix, 345, 155, "utf8");
  let checksum = 0;
  for (const byte of buffer) checksum += byte;
  const text = checksum.toString(8).padStart(6, "0");
  buffer.write(text, 148, 6, "ascii");
  buffer[154] = 0;
  buffer[155] = 0x20;
  return buffer;
}

/** Splits "./path" into ustar's prefix/name fields, or asks for a PAX path record. */
function splitName(full, fallback) {
  if (Buffer.byteLength(full, "utf8") <= 100) return { name: full, prefix: "" };
  let split = null;
  for (let index = 0; index < full.length; index += 1) {
    if (full[index] !== "/" || index === 0) continue;
    const prefix = full.slice(0, index);
    const name = full.slice(index + 1);
    if (Buffer.byteLength(prefix, "utf8") <= 155 && Buffer.byteLength(name, "utf8") <= 100) split = { prefix, name };
  }
  if (split) return split;
  return { name: fallback, prefix: "", paxPath: full };
}

/** A deterministic POSIX.1-2001 PAX record carrying one path. */
function paxPathRecord(path) {
  const body = " path=" + path + "\n";
  const bodyBytes = Buffer.byteLength(body, "utf8");
  let total = bodyBytes + 1;
  while (String(total).length + bodyBytes !== total) total += 1;
  return Buffer.from(String(total) + body, "utf8");
}

function padToBlock(length) {
  return (BLOCK - (length % BLOCK)) % BLOCK;
}

async function* tarChunks(entries, mtime) {
  let written = 0;
  let index = 0;
  for (const entry of entries) {
    const full = entry.rel === "." ? "./" : "./" + entry.rel;
    const fallback = (entry.dir ? "./PaxDir/" : "./PaxFile/") + String(index);
    const split = splitName(full, fallback);
    if (split.paxPath) {
      const content = paxPathRecord(split.paxPath);
      const paxHeader = tarHeader({ name: "./PaxHeaders/" + String(index), mode: 0o644, size: content.length, mtime, type: "x" });
      yield paxHeader;
      yield content;
      const pad = padToBlock(content.length);
      if (pad) yield Buffer.alloc(pad);
      written += BLOCK + content.length + pad;
    }
    const mode = entry.dir ? 0o755 : (entry.mode & 0o111) !== 0 ? 0o755 : 0o644;
    const header = tarHeader({ name: split.name, prefix: split.prefix, mode, size: entry.dir ? 0 : entry.size, mtime, type: entry.dir ? "5" : "0" });
    yield header;
    written += BLOCK;
    if (!entry.dir) {
      for await (const chunk of createReadStream(entry.full, { highWaterMark: 1 << 20 })) {
        yield chunk;
        written += chunk.length;
      }
      const pad = padToBlock(entry.size);
      if (pad) {
        yield Buffer.alloc(pad);
        written += pad;
      }
    }
    index += 1;
  }
  yield Buffer.alloc(BLOCK);
  yield Buffer.alloc(BLOCK);
  written += 2 * BLOCK;
  const recordPad = (RECORD - (written % RECORD)) % RECORD;
  if (recordPad) yield Buffer.alloc(recordPad);
}

/** Writes a deterministic gzip-compressed ustar archive of stageDir to archivePath. */
export async function writeRuntimeArchive(stageDir, archivePath, { mtime = archiveMtime(), level = 9 } = {}) {
  if (!Number.isInteger(mtime) || mtime < 0) throw new Error("The archive mtime must be a non-negative integer.");
  if (!Number.isInteger(level) || level < 1 || level > 9) throw new Error("The gzip level must be an integer between 1 and 9.");
  const entries = collectEntries(stageDir);
  mkdirSync(dirname(archivePath), { recursive: true });
  const temp = archivePath + ".tmp";
  rmSync(temp, { force: true });
  try {
    await pipeline(Readable.from(tarChunks(entries, mtime)), createGzip({ level }), createWriteStream(temp));
    const header = Buffer.alloc(10);
    const fd = openSync(temp, "r+");
    try {
      readSync(fd, header, 0, 10, 0);
      if (header[0] !== 0x1f || header[1] !== 0x8b) throw new Error("The gzip stream has no gzip header.");
      writeSync(fd, GZIP_HEADER, 0, 10, 0);
    } finally {
      closeSync(fd);
    }
    renameSync(temp, archivePath);
  } catch (error) {
    rmSync(temp, { force: true });
    throw error;
  }
  return { archive: archivePath, sha256: sha256File(archivePath), bytes: statSync(archivePath).size };
}
