// Auto-memory rollback for Claude sessions, ported from T3 Code's claudeAutoMemoryRollback.ts.
// Streams transcript JSONL, walks the active branch from headUuid back to cursorUuid (exclusive),
// reconstructs before/after for Write and Edit (including replaceAll), ignores frontmatter
// `modified:` timestamps, stops on interleaved external writes, and restores/unlinks on disk
// only when the current file content still matches expected.

import { createReadStream, lstatSync, realpathSync } from "node:fs";
import { lstat, readdir, readFile, realpath, stat, unlink, writeFile } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { createInterface } from "node:readline";

const stringOrUndefined = (value) => (typeof value === "string" ? value : undefined);

function field(obj, key) {
  return obj !== null && typeof obj === "object" ? obj[key] : undefined;
}

function fileWrite(result) {
  const filePath = stringOrUndefined(field(result, "filePath"));
  if (filePath === undefined) return undefined;
  const originalFile = field(result, "originalFile");
  const before = originalFile === null ? null : stringOrUndefined(originalFile);
  const written = stringOrUndefined(field(result, "content"));
  if (written !== undefined && before !== undefined) return { filePath, before, after: written };
  const oldString = stringOrUndefined(field(result, "oldString"));
  const newString = stringOrUndefined(field(result, "newString"));
  if (typeof before !== "string" || oldString === undefined || newString === undefined) {
    return undefined;
  }
  const after =
    field(result, "replaceAll") === true
      ? before.replaceAll(oldString, () => newString)
      : before.replace(oldString, () => newString);
  return { filePath, before, after };
}

// Claude Code stamps a note's frontmatter `modified:` line on every write, after the content the
// transcript records.
export function withoutModifiedStamp(content) {
  if (!content.startsWith("---\n")) return content;
  const end = content.indexOf("\n---", 3);
  if (end === -1) return content;
  return content.slice(0, end).replace(/\r?\n[ \t]*modified:[^\n]*/g, "") + content.slice(end);
}

export function isUnchangedSinceRemovedWrite(current, restore) {
  return (
    current !== undefined &&
    withoutModifiedStamp(current) === withoutModifiedStamp(restore.expected)
  );
}

function finalizeClaudeAutoMemoryRestores(removed) {
  const restores = new Map();
  // Another session wrote between two removed writes; undo only the removed writes after it.
  const interleaved = new Set();
  for (const write of removed) {
    if (interleaved.has(write.filePath)) continue;
    const newer = restores.get(write.filePath);
    if (
      newer !== undefined &&
      (newer.restore === null ||
        withoutModifiedStamp(newer.restore) !== withoutModifiedStamp(write.after))
    ) {
      interleaved.add(write.filePath);
      continue;
    }
    restores.set(write.filePath, {
      filePath: write.filePath,
      expected: newer?.expected ?? write.after,
      restore: write.before,
    });
  }
  return [...restores.values()];
}

export function createClaudeAutoMemoryRestoreCollector(isMemoryPath) {
  const entries = new Map();
  let lastUuid;

  return {
    push(line) {
      if (line.length === 0) return;
      let entry;
      try {
        entry = JSON.parse(line);
      } catch {
        return;
      }
      const uuid = stringOrUndefined(field(entry, "uuid"));
      if (uuid === undefined || field(entry, "isSidechain") === true) return;
      const result = field(entry, "toolUseResult");
      const filePath = stringOrUndefined(field(result, "filePath"));
      entries.set(uuid, {
        parentUuid:
          stringOrUndefined(field(entry, "parentUuid")) ??
          stringOrUndefined(field(entry, "logicalParentUuid")),
        write: filePath !== undefined && isMemoryPath(filePath) ? fileWrite(result) : undefined,
      });
      lastUuid = uuid;
    },
    resolve({ headUuid, cursorUuid }) {
      const removed = [];
      const visited = new Set();
      let uuid = headUuid ?? lastUuid;
      while (uuid !== undefined && uuid !== cursorUuid && !visited.has(uuid)) {
        visited.add(uuid);
        const entry = entries.get(uuid);
        if (entry === undefined) break;
        if (entry.write !== undefined) removed.push(entry.write);
        uuid = entry.parentUuid;
      }
      // Without reaching the cursor the walk cannot tell removed turns from kept ones.
      if (cursorUuid !== null && uuid !== cursorUuid) return [];
      return finalizeClaudeAutoMemoryRestores(removed);
    },
  };
}

export function claudeAutoMemoryRestores({ transcriptLines, headUuid, cursorUuid, isMemoryPath }) {
  const collector = createClaudeAutoMemoryRestoreCollector(isMemoryPath);
  for (const line of transcriptLines) collector.push(line);
  return collector.resolve({ headUuid, cursorUuid });
}

function parseMemorySegments(projectsDir, filePath) {
  const resolvedProjects = path.resolve(projectsDir);
  const resolvedFile = path.resolve(filePath);
  const relative = path.relative(resolvedProjects, resolvedFile);
  if (!relative || path.isAbsolute(relative)) return null;
  const [project, folder, ...rest] = relative.split(path.sep);
  if (!project || project === "." || project === ".." || folder !== "memory" || rest.length === 0) {
    return null;
  }
  if (rest.some((seg) => seg === "" || seg === "." || seg === "..")) return null;
  const memoryDir = path.join(resolvedProjects, project, "memory");
  return { resolvedFile, memoryDir, rest };
}

function isWithinRealDir(realBase, realTarget) {
  const rel = path.relative(realBase, realTarget);
  return rel === "" || (!rel.startsWith("..") && !path.isAbsolute(rel));
}

export function isClaudeMemoryPath(projectsDir, filePath) {
  const parsed = parseMemorySegments(projectsDir, filePath);
  if (!parsed) return false;
  try {
    const memStat = lstatSync(parsed.memoryDir);
    if (memStat.isSymbolicLink() || !memStat.isDirectory()) return false;
    let current = parsed.memoryDir;
    for (let i = 0; i < parsed.rest.length; i += 1) {
      current = path.join(current, parsed.rest[i]);
      const info = lstatSync(current);
      if (info.isSymbolicLink()) return false;
      if (i < parsed.rest.length - 1 ? !info.isDirectory() : !info.isFile()) return false;
    }
    const realMemDir = realpathSync(parsed.memoryDir);
    const realParent = realpathSync(path.dirname(parsed.resolvedFile));
    return isWithinRealDir(realMemDir, realParent);
  } catch {
    return false;
  }
}

async function verifySafeMemoryFile(projectsDir, filePath) {
  const parsed = parseMemorySegments(projectsDir, filePath);
  if (!parsed) return false;
  try {
    const memStat = await lstat(parsed.memoryDir);
    if (memStat.isSymbolicLink() || !memStat.isDirectory()) return false;
    let current = parsed.memoryDir;
    for (let i = 0; i < parsed.rest.length; i += 1) {
      current = path.join(current, parsed.rest[i]);
      const info = await lstat(current);
      if (info.isSymbolicLink()) return false;
      if (i < parsed.rest.length - 1 ? !info.isDirectory() : !info.isFile()) return false;
    }
    const [realMemDir, realParent] = await Promise.all([
      realpath(parsed.memoryDir),
      realpath(path.dirname(parsed.resolvedFile)),
    ]);
    return isWithinRealDir(realMemDir, realParent);
  } catch {
    return false;
  }
}

export async function locateClaudeTranscript(projectsDir, engineSessionId) {
  if (!projectsDir || !engineSessionId) return undefined;
  let dirents;
  try {
    dirents = await readdir(projectsDir, { withFileTypes: true });
  } catch {
    return undefined;
  }
  let newest;
  for (const dirent of dirents) {
    if (!dirent.isDirectory()) continue;
    const candidate = path.join(projectsDir, dirent.name, `${engineSessionId}.jsonl`);
    try {
      const info = await stat(candidate);
      if (!info.isFile()) continue;
      const mtime = info.mtimeMs ?? 0;
      if (newest === undefined || mtime > newest.mtime) newest = { path: candidate, mtime };
    } catch {
      // candidate absent
    }
  }
  return newest?.path;
}

export async function undoRemovedAutoMemoryWrites({
  transcriptPath,
  claudeProjectsDir,
  engineSessionId,
  headUuid,
  cursorUuid,
}) {
  const projectsDir = claudeProjectsDir ?? path.join(os.homedir(), ".claude", "projects");
  const resolvedTranscript =
    transcriptPath ?? (await locateClaudeTranscript(projectsDir, engineSessionId));
  if (!resolvedTranscript) return [];

  const collector = createClaudeAutoMemoryRestoreCollector((filePath) =>
    isClaudeMemoryPath(projectsDir, filePath),
  );

  const rl = createInterface({
    input: createReadStream(resolvedTranscript, { encoding: "utf8" }),
    crlfDelay: Infinity,
  });
  for await (const line of rl) {
    collector.push(line);
  }

  const restores = collector.resolve({ headUuid, cursorUuid });
  const applied = [];
  for (const restore of restores) {
    if (!(await verifySafeMemoryFile(projectsDir, restore.filePath))) continue;
    let current;
    try {
      current = await readFile(restore.filePath, "utf8");
    } catch {
      current = undefined;
    }
    if (!isUnchangedSinceRemovedWrite(current, restore)) continue;
    if (!(await verifySafeMemoryFile(projectsDir, restore.filePath))) continue;
    if (restore.restore === null) {
      await unlink(restore.filePath);
    } else {
      await writeFile(restore.filePath, restore.restore, "utf8");
    }
    applied.push(restore.filePath);
  }
  return applied;
}
