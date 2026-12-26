// Tests for the deterministic release archive writer and staged-tree normalisation.
// Synthetic trees only: no runtime build, no network.
import assert from "node:assert/strict";
import { chmodSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { execFileSync } from "node:child_process";
import { gunzipSync } from "node:zlib";
import { archiveMtime, normalizeStageTimes, writeRuntimeArchive } from "./archive.mjs";
import { pinMtimes } from "./pin-mtimes.mjs";

function tempDir(t) {
  const dir = mkdtempSync(join(tmpdir(), "orbyn-archive-test-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return dir;
}

function makeTree(stage, { mtime = 1700000000, reverse = false } = {}) {
  mkdirSync(join(stage, "dir"), { recursive: true });
  mkdirSync(join(stage, "empty"), { recursive: true });
  mkdirSync(join(stage, "deep"), { recursive: true });
  const script = "#!/bin/sh\necho ok\n";
  const files = [
    ["a.txt", "alpha\n", 0o644], ["b.txt", "beta\n", 0o644], ["dir/c.txt", "gamma\n", 0o644],
    ["dir/run.sh", script, 0o755], ["dir/source.sh", script, 0o644],
  ];
  const ordered = reverse ? [...files].reverse() : files;
  for (const [rel, content, mode] of ordered) {
    const full = join(stage, ...rel.split("/"));
    writeFileSync(full, content);
    chmodSync(full, mode);
    utimesSync(full, mtime + 100, mtime + 100);
  }
  writeFileSync(join(stage, ".DS_Store"), "ignored");
  utimesSync(join(stage, ".DS_Store"), mtime + 100, mtime + 100);
  const longPath = "deep/" + Array.from({ length: 30 }, (_, index) => "segment-" + String(index).padStart(2, "0")).join("/") + "/file.txt";
  mkdirSync(dirname(join(stage, ...longPath.split("/"))), { recursive: true });
  writeFileSync(join(stage, ...longPath.split("/")), "long\n");
  utimesSync(join(stage, ...longPath.split("/")), mtime + 100, mtime + 100);
  return { longPath: "./" + longPath };
}

function field(header, offset, length) {
  return header.subarray(offset, offset + length).toString("utf8").replace(/\0.*$/, "");
}

function parseTar(tar) {
  const entries = [];
  let paxPath = null;
  let offset = 0;
  while (offset + 512 <= tar.length) {
    const header = tar.subarray(offset, offset + 512);
    if (header.every((byte) => byte === 0)) break;
    const name = field(header, 0, 100);
    const prefix = field(header, 345, 155);
    const size = parseInt(field(header, 124, 12) || "0", 8);
    const mode = parseInt(field(header, 100, 8) || "0", 8);
    const mtime = parseInt(field(header, 136, 12) || "0", 8);
    const uid = parseInt(field(header, 108, 8) || "0", 8);
    const gid = parseInt(field(header, 116, 8) || "0", 8);
    const type = String.fromCharCode(header[156]);
    const dataStart = offset + 512;
    const data = tar.subarray(dataStart, dataStart + size);
    offset = dataStart + Math.ceil(size / 512) * 512;
    if (type === "x") {
      const match = / path=([^\n]*)\n/.exec(data.toString("utf8"));
      assert.ok(match, "PAX path record is well-formed");
      paxPath = match[1];
      continue;
    }
    assert.equal(type === "5" || type === "0", true, "only directories and regular files are written");
    entries.push({ path: paxPath ?? (prefix ? prefix + "/" + name : name), type, mode, mtime, uid, gid, data: data.toString("utf8") });
    paxPath = null;
  }
  return entries;
}

test("the same tree produces the same archive regardless of file mtimes and creation order", async (t) => {
  const base = tempDir(t);
  const stageA = join(base, "a");
  const stageB = join(base, "b");
  const a = makeTree(stageA, { mtime: 1600000000, reverse: false });
  const b = makeTree(stageB, { mtime: 1700000000, reverse: true });
  assert.equal(a.longPath, b.longPath);
  assert.ok(a.longPath.length > 255, "the fixture exercises the PAX path fallback");

  const archiveA = join(base, "a.tar.gz");
  const archiveB = join(base, "b.tar.gz");
  const first = await writeRuntimeArchive(stageA, archiveA, { mtime: 0 });
  const second = await writeRuntimeArchive(stageB, archiveB, { mtime: 0 });
  assert.equal(first.sha256, second.sha256, "different mtimes and creation order must still hash identically");
  assert.equal(readFileSync(archiveA).subarray(0, 10).toString("hex"), "1f8b0800000000000203", "gzip header is fixed");
  assert.deepEqual(gunzipSync(readFileSync(archiveA)), gunzipSync(readFileSync(archiveB)));

  const entries = parseTar(gunzipSync(readFileSync(archiveA)));
  const paths = entries.map((entry) => entry.path);
  assert.equal(paths[0], "./");
  assert.equal(new Set(paths).size, paths.length, "every path appears once");
  // Depth-first byte order: root, then a.txt, b.txt, deep/... (including the long file), dir/..., empty.
  const at = (path) => paths.indexOf(path);
  for (const path of ["./a.txt", "./b.txt", "./deep", a.longPath, "./dir", "./dir/c.txt", "./dir/run.sh", "./empty"]) {
    assert.notEqual(at(path), -1, path + " is archived");
  }
  assert.ok(at("./a.txt") < at("./b.txt"));
  assert.ok(at("./b.txt") < at("./deep"));
  assert.ok(at("./deep") < at(a.longPath));
  assert.ok(at(a.longPath) < at("./dir"));
  assert.ok(at("./dir") < at("./dir/c.txt"));
  assert.ok(at("./dir/c.txt") < at("./dir/run.sh"));
  assert.ok(at("./dir/run.sh") < at("./dir/source.sh"));
  assert.ok(at("./dir/source.sh") < at("./empty"));
  // Node on Windows cannot set POSIX execute bits. A shebang or .sh suffix alone never grants them.
  const executable = process.platform !== "win32";
  assert.equal((statSync(join(stageA, "dir", "run.sh")).mode & 0o111) !== 0, executable);
  for (const entry of entries) {
    assert.equal(entry.mtime, 0, "every tar header records the fixed mtime");
    assert.equal(entry.uid, 0);
    assert.equal(entry.gid, 0);
    const isExecutable = executable && entry.path === "./dir/run.sh";
    assert.equal(entry.mode, entry.type === "5" || isExecutable ? 0o755 : 0o644, entry.path);
  }
  assert.equal(entries.find((entry) => entry.path === "./a.txt").data, "alpha\n");
  assert.equal(entries.find((entry) => entry.path === a.longPath).data, "long\n");
  assert.equal(entries.some((entry) => entry.path.includes(".DS_Store")), false, "ignored host files stay out");
  assert.equal(execFileSync("tar", ["-xOzf", archiveA, "./dir/c.txt"], { encoding: "utf8" }), "gamma\n", "system tar extracts the archive");
});

test("SOURCE_DATE_EPOCH selects the recorded time", async (t) => {
  const base = tempDir(t);
  const stage = join(base, "stage");
  makeTree(stage);
  assert.equal(archiveMtime({}), 0);
  assert.equal(archiveMtime({ SOURCE_DATE_EPOCH: "" }), 0);
  assert.equal(archiveMtime({ SOURCE_DATE_EPOCH: "1700000000" }), 1700000000);
  assert.throws(() => archiveMtime({ SOURCE_DATE_EPOCH: "-1" }), /SOURCE_DATE_EPOCH/);
  assert.throws(() => archiveMtime({ SOURCE_DATE_EPOCH: "soon" }), /SOURCE_DATE_EPOCH/);
  const archive = join(base, "stage.tar.gz");
  await writeRuntimeArchive(stage, archive, { mtime: 1700000000 });
  const entries = parseTar(gunzipSync(readFileSync(archive)));
  assert.equal(entries[0].mtime, 1700000000);
  assert.equal(entries.find((entry) => entry.path === "./b.txt").mtime, 1700000000);
});

test("normalizeStageTimes fixes file and directory mtimes", (t) => {
  const stage = join(tempDir(t), "stage");
  makeTree(stage, { mtime: 1600000000 });
  normalizeStageTimes(stage, 1700000000);
  for (const rel of [".", "a.txt", "dir", "dir/c.txt", "deep", "empty"]) {
    const full = rel === "." ? stage : join(stage, ...rel.split("/"));
    assert.equal(Math.floor(statSync(full).mtimeMs / 1000), 1700000000, rel + " has the fixed mtime");
  }
});

test("symlinks are refused instead of archived", async (t) => {
  const base = tempDir(t);
  const stage = join(base, "stage");
  mkdirSync(stage, { recursive: true });
  writeFileSync(join(stage, "real.txt"), "real\n");
  symlinkSync("real.txt", join(stage, "link.txt"));
  await assert.rejects(() => writeRuntimeArchive(stage, join(base, "stage.tar.gz"), { mtime: 0 }), /symlink/);
});

test("pinMtimes pins regular files and directories but never follows a symlink", (t) => {
  const dir = tempDir(t);
  const outside = tempDir(t);
  mkdirSync(join(dir, "nested"));
  writeFileSync(join(dir, "file.txt"), "x");
  writeFileSync(join(dir, "nested", "inner.txt"), "y");
  writeFileSync(join(outside, "target.txt"), "z");
  symlinkSync(join(outside, "target.txt"), join(dir, "link"));
  utimesSync(join(outside, "target.txt"), 1600000000, 1600000000);
  pinMtimes(dir, 315532800);
  assert.equal(statSync(join(dir, "file.txt")).mtimeMs, 315532800 * 1000);
  assert.equal(statSync(join(dir, "nested", "inner.txt")).mtimeMs, 315532800 * 1000);
  assert.equal(statSync(join(dir, "nested")).mtimeMs, 315532800 * 1000);
  assert.equal(statSync(dir).mtimeMs, 315532800 * 1000);
  assert.equal(lstatSync(join(dir, "link")).isSymbolicLink(), true);
  assert.equal(
    statSync(join(outside, "target.txt")).mtimeMs,
    1600000000 * 1000,
    "a symlink target outside the tree keeps its time",
  );
});
