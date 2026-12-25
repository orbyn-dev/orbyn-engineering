/**
 * In-memory checkout file store for the mock Explorer and Code workspace routes.
 *
 * Keeps isolated mutable state per `(projectId, worktreeId)` checkout so edits,
 * file actions, staging, and search stay deterministic across checkouts and reset
 * cleanly between tests.
 */
import type { FileContent } from "../../src/api/types.ts";
import type { CheckoutSearchResults } from "../../src/generated/CheckoutSearchResults.ts";
import type { ExplorerChange } from "../../src/generated/ExplorerChange.ts";
import type { ExplorerEntry } from "../../src/generated/ExplorerEntry.ts";
import type { ExplorerTree } from "../../src/generated/ExplorerTree.ts";
import type { ExplorerWorktree } from "../../src/generated/ExplorerWorktree.ts";
import type { FileDiff } from "../../src/generated/FileDiff.ts";
import type { SearchHit } from "../../src/generated/SearchHit.ts";
import { err, type MockResponse } from "../api/types.ts";
import {
  APP_SEED,
  CAPPED_DIR,
  CAPPED_TOTAL,
  MAX_FULL_READ_BYTES,
  MAX_HITS,
  MAX_READ_BYTES,
  SITE_SEED,
  ancestorsOf,
  byteLength,
  defaultFileContent,
  isBinaryPath,
  isInsideIgnoringCase,
  parentDir,
  validateRelPath,
  validateTreePath,
} from "./checkoutFixtures.ts";

export { MAX_FULL_READ_BYTES, MAX_HITS, MAX_READ_BYTES } from "./checkoutFixtures.ts";

interface StoredFile {
  content: string;
  revision: string;
  change: ExplorerChange | null;
  binary: boolean;
  /** Non-null when renamed from a known path so diffs keep rename metadata. */
  renamedFrom?: string;
}

interface CheckoutFilesState {
  files: Map<string, StoredFile>;
  dirs: Set<string>;
  staged: Set<string>;
  revCounter: number;
}

export interface CheckoutContext {
  projectId: string;
  repoId: string | null;
  git: boolean;
  trusted: boolean;
  worktree: ExplorerWorktree;
  locked: boolean;
}

const sortedEntries = (entries: ExplorerEntry[]) =>
  entries.sort((a, b) => (a.kind === b.kind ? a.name.localeCompare(b.name) : a.kind === "directory" ? -1 : 1));

function lockedError(ctx: CheckoutContext): MockResponse {
  const running = ctx.worktree.threads.some((thread) => thread.running);
  return err(403, "policy_denied", running ? "This worktree has an active session." : "This checkout is read-only.");
}

export function createCheckoutFilesStore() {
  const stores = new Map<string, CheckoutFilesState>();

  function getStore(ctx: CheckoutContext): CheckoutFilesState {
    const key = `${ctx.projectId}:${ctx.repoId || ctx.projectId}:${ctx.worktree.id}`;
    const existing = stores.get(key);
    if (existing) return existing;

    const branchLabel = ctx.worktree.branch ?? ctx.worktree.name;
    const seed = ctx.projectId === "p-app" ? APP_SEED : SITE_SEED;
    const files = new Map<string, StoredFile>();
    const dirs = new Set<string>();
    for (const [entryPath, change] of seed) {
      if (entryPath.endsWith("/")) {
        const dir = entryPath.slice(0, -1);
        dirs.add(dir);
        for (const ancestor of ancestorsOf(dir)) dirs.add(ancestor);
        continue;
      }
      const binary = isBinaryPath(entryPath);
      const content = change === "deleted" ? "" : defaultFileContent(entryPath, branchLabel);
      files.set(entryPath, {
        content,
        revision: `rev-${ctx.worktree.id}-${entryPath}-0`,
        change,
        binary,
        ...(entryPath === "src/auth/login.ts" ? { renamedFrom: "src/auth/signin.ts" } : {}),
      });
      for (const ancestor of ancestorsOf(entryPath)) dirs.add(ancestor);
    }
    const staged = new Set<string>(ctx.projectId === "p-app" ? ["src/main.rs"] : []);
    const created: CheckoutFilesState = { files, dirs, staged, revCounter: 0 };
    stores.set(key, created);
    return created;
  }

  function hasLiveFile(store: CheckoutFilesState, path: string): boolean {
    const file = store.files.get(path);
    return Boolean(file && file.change !== "deleted");
  }

  function hasDir(store: CheckoutFilesState, dir: string): boolean {
    if (!dir) return true;
    if (store.dirs.has(dir)) return true;
    const prefix = `${dir}/`;
    for (const [filePath, file] of store.files) {
      if (file.change !== "deleted" && filePath.startsWith(prefix)) return true;
    }
    return false;
  }

  function nextRevision(ctx: CheckoutContext, store: CheckoutFilesState, path: string): string {
    store.revCounter += 1;
    return `rev-${ctx.worktree.id}-${path}-${store.revCounter}`;
  }

  function level(store: CheckoutFilesState, folderPath: string): ExplorerEntry[] {
    const base = folderPath ? `${folderPath}/` : "";
    const seen = new Map<string, ExplorerEntry>();

    for (const dir of store.dirs) {
      if (!dir.startsWith(base)) continue;
      const [first] = dir.slice(base.length).split("/");
      if (!first) continue;
      const entryPath = `${base}${first}`;
      if (!seen.has(first)) {
        seen.set(first, {
          name: first,
          path: entryPath,
          kind: "directory",
          size: null,
          ignored: false,
          change: null,
          has_changes: false,
        });
      }
    }

    for (const [filePath, file] of store.files) {
      if (!filePath.startsWith(base)) continue;
      const [first, ...rest] = filePath.slice(base.length).split("/");
      if (!first) continue;
      const isDir = rest.length > 0;
      const entryPath = `${base}${first}`;
      const held = seen.get(first);
      if (!held) {
        seen.set(first, {
          name: first,
          path: entryPath,
          kind: isDir ? "directory" : "file",
          size: isDir ? null : file.binary ? 120 : byteLength(file.content),
          ignored: false,
          change: isDir ? null : file.change,
          has_changes: isDir && file.change !== null,
        });
      } else if (isDir && file.change !== null) {
        held.has_changes = true;
      }
    }
    return sortedEntries([...seen.values()]);
  }

  function tree(ctx: CheckoutContext, rawPath: string, filterRaw: string | null): MockResponse {
    const path = validateTreePath(rawPath);
    if (path === null) return err(400, "invalid_input", "That path is outside this worktree.");
    const store = getStore(ctx);
    if (path !== "" && !hasDir(store, path)) return err(404, "not_found", "Folder not found.");
    const filter = filterRaw?.toLowerCase() ?? "";
    const entries = level(store, path).filter((entry) => !filter || entry.name.toLowerCase().includes(filter));
    const capped = ctx.projectId === "p-app" && path === CAPPED_DIR && !filter;
    const body: ExplorerTree = {
      worktree_id: ctx.worktree.id,
      path,
      entries,
      truncated: capped,
      total: capped ? CAPPED_TOTAL : entries.length,
      total_at_least: false,
      changes: "ready",
      read_only: ctx.locked,
    };
    return { status: 200, body };
  }

  function readLegacyFile(ctx: CheckoutContext, rawPath: string): MockResponse {
    const path = validateRelPath(rawPath);
    if (path === null) return err(400, "invalid_input", "That path is outside this worktree.");
    const store = getStore(ctx);
    const found = store.files.get(path);
    if (!found || found.change === "deleted") return err(404, "not_found", "File not found.");
    const size = found.binary ? 120 : byteLength(found.content);
    return {
      status: 200,
      body: {
        worktree_id: ctx.worktree.id,
        path,
        kind: found.binary ? "binary" : "text",
        content: found.binary ? "" : found.content,
        size,
        revision: found.binary ? null : found.revision,
        change: found.change,
        read_only: ctx.locked,
      },
    };
  }

  function readContent(ctx: CheckoutContext, rawPath: string, full: boolean): MockResponse {
    const path = validateRelPath(rawPath);
    if (path === null) return err(400, "invalid_input", "That path is outside this worktree.");
    const store = getStore(ctx);
    const file = store.files.get(path);
    if (!file || file.change === "deleted") return err(404, "not_found", "File not found.");
    const limit = full ? MAX_FULL_READ_BYTES : MAX_READ_BYTES;
    if (file.binary) {
      const body: FileContent = {
        path,
        content: "",
        revision: file.revision,
        size: 120,
        binary: true,
        truncated: false,
        max_bytes: limit,
        read_only: ctx.locked,
      };
      return { status: 200, body };
    }
    const size = byteLength(file.content);
    if (size > limit) {
      if (full) {
        return err(413, "file_too_large", "File is too large to open.", { size, limit_bytes: limit });
      }
      const body: FileContent = {
        path,
        content: "",
        revision: "",
        size,
        binary: false,
        truncated: true,
        max_bytes: MAX_READ_BYTES,
        read_only: ctx.locked,
      };
      return { status: 200, body };
    }
    const body: FileContent = {
      path,
      content: file.content,
      revision: file.revision,
      size,
      binary: false,
      truncated: false,
      max_bytes: limit,
      read_only: ctx.locked,
    };
    return { status: 200, body };
  }

  function saveContent(ctx: CheckoutContext, data: Record<string, unknown>): MockResponse {
    if (!ctx.trusted) return err(403, "folder_untrusted", "Trust this folder before making changes.");
    if (ctx.locked) return lockedError(ctx);

    if (data.repo_id !== undefined && data.repo_id !== null) {
      if (typeof data.repo_id !== "string" || data.repo_id !== ctx.repoId) {
        return err(400, "invalid_input", "The edit names another repository.");
      }
    }
    const path = validateRelPath(data.path);
    if (!path) return err(400, "invalid_input", "Choose a valid workspace-relative file path.");
    if (typeof data.content !== "string" || data.content.includes("\0")) {
      return err(400, "invalid_input", "Choose a text file to save.");
    }
    const content = data.content;
    const size = byteLength(content);
    if (size > MAX_FULL_READ_BYTES) {
      return err(413, "file_too_large", "File is too large to save.", { size, limit_bytes: MAX_FULL_READ_BYTES });
    }
    if (data.base_revision !== undefined && data.base_revision !== null && typeof data.base_revision !== "string") {
      return err(400, "invalid_input", "base_revision must be a string or null.");
    }
    const baseRevision = typeof data.base_revision === "string" ? data.base_revision : null;

    const store = getStore(ctx);
    if (store.dirs.has(path)) return err(400, "invalid_input", "Cannot save over a directory.");
    const parent = parentDir(path);
    if (parent && !hasDir(store, parent)) return err(404, "not_found", "Parent folder does not exist.");

    const existing = store.files.get(path);
    if (existing && existing.change !== "deleted" && existing.binary) {
      return err(403, "policy_denied", "This file is read-only.");
    }
    const currentRevision = existing && existing.change !== "deleted" ? existing.revision : null;
    if (baseRevision !== currentRevision) {
      return err(409, "file_conflict", "The file changed on disk.", { revision: currentRevision });
    }

    const revision = nextRevision(ctx, store, path);
    const nextChange: ExplorerChange | null = !existing
      ? "untracked"
      : existing.change === "deleted" || existing.change === null
        ? "modified"
        : existing.change;
    store.files.set(path, {
      content,
      revision,
      change: nextChange,
      binary: false,
      ...(existing?.renamedFrom ? { renamedFrom: existing.renamedFrom } : {}),
    });
    for (const ancestor of ancestorsOf(path)) store.dirs.add(ancestor);

    const body: FileContent = {
      path,
      content,
      revision,
      size,
      binary: false,
      truncated: false,
      max_bytes: MAX_FULL_READ_BYTES,
      read_only: false,
    };
    return { status: 200, body };
  }

  function fileAction(ctx: CheckoutContext, data: Record<string, unknown>): MockResponse {
    if (!ctx.trusted) return err(403, "folder_untrusted", "Trust this folder before making changes.");
    if (ctx.locked) return lockedError(ctx);

    const action = data.action;
    if (data.repo_id !== undefined && data.repo_id !== null) {
      if (typeof data.repo_id !== "string" || data.repo_id !== ctx.repoId) {
        return err(400, "invalid_input", "The edit names another repository.");
      }
    }
    const path = validateRelPath(data.path);
    if (!path) return err(400, "invalid_input", "Choose a valid workspace-relative path.");
    const store = getStore(ctx);

    if (action === "create_file") {
      if (hasLiveFile(store, path) || hasDir(store, path)) {
        return err(400, "invalid_input", "The destination already exists.");
      }
      const parent = parentDir(path);
      if (parent && !hasDir(store, parent)) return err(404, "not_found", "Parent folder does not exist.");
      const prev = store.files.get(path);
      store.files.set(path, {
        content: "",
        revision: nextRevision(ctx, store, path),
        change: prev?.change === "deleted" ? "modified" : "untracked",
        binary: false,
      });
      return { status: 204 };
    }

    if (action === "create_directory") {
      if (hasLiveFile(store, path) || hasDir(store, path)) {
        return err(400, "invalid_input", "The destination already exists.");
      }
      const parent = parentDir(path);
      if (parent && !hasDir(store, parent)) return err(404, "not_found", "Parent folder does not exist.");
      store.dirs.add(path);
      return { status: 204 };
    }

    if (action === "move") {
      const destination = validateRelPath(data.destination);
      if (!destination) return err(400, "invalid_input", "Choose a valid destination path.");
      const isFile = hasLiveFile(store, path);
      const isDir = !isFile && hasDir(store, path);
      if (!isFile && !isDir) return err(404, "not_found", "File not found.");
      if (hasLiveFile(store, destination) || hasDir(store, destination)) {
        return err(400, "invalid_input", "The destination already exists.");
      }
      const destParent = parentDir(destination);
      if (destParent && !hasDir(store, destParent)) {
        return err(404, "not_found", "Parent folder does not exist.");
      }
      if (isDir) {
        if (destination === path || destination.startsWith(`${path}/`) || isInsideIgnoringCase(destination, path)) {
          return err(400, "invalid_input", "A folder cannot move inside itself.");
        }
        const srcParent = parentDir(path);
        if (srcParent) store.dirs.add(srcParent);
        const prefix = `${path}/`;
        const movedDirs = [...store.dirs].filter((dir) => dir === path || dir.startsWith(prefix));
        for (const dir of movedDirs) store.dirs.delete(dir);
        for (const dir of movedDirs) {
          store.dirs.add(dir === path ? destination : `${destination}${dir.slice(path.length)}`);
        }
        store.dirs.add(destination);
        const movedFiles = [...store.files.entries()].filter(
          ([filePath, file]) => file.change !== "deleted" && filePath.startsWith(prefix),
        );
        for (const [filePath, record] of movedFiles) {
          store.files.delete(filePath);
          const targetPath = `${destination}${filePath.slice(path.length)}`;
          store.files.set(targetPath, {
            ...record,
            revision: nextRevision(ctx, store, targetPath),
            change: record.change === "untracked" ? "untracked" : "renamed",
            renamedFrom: record.renamedFrom ?? filePath,
          });
          if (store.staged.delete(filePath)) store.staged.add(targetPath);
        }
        return { status: 204 };
      }

      const record = store.files.get(path)!;
      const srcParent = parentDir(path);
      if (srcParent) store.dirs.add(srcParent);
      store.files.delete(path);
      store.files.set(destination, {
        ...record,
        revision: nextRevision(ctx, store, destination),
        change: record.change === "untracked" ? "untracked" : "renamed",
        renamedFrom: record.renamedFrom ?? path,
      });
      if (store.staged.delete(path)) store.staged.add(destination);
      return { status: 204 };
    }

    if (action === "delete") {
      if (hasLiveFile(store, path)) {
        const record = store.files.get(path)!;
        const srcParent = parentDir(path);
        if (srcParent) store.dirs.add(srcParent);
        store.staged.delete(path);
        if (record.change === "untracked") {
          store.files.delete(path);
        } else {
          store.files.set(path, { ...record, content: "", change: "deleted" });
        }
        return { status: 204 };
      }
      if (hasDir(store, path)) {
        const prefix = `${path}/`;
        const hasChildFile = [...store.files.entries()].some(
          ([filePath, file]) => file.change !== "deleted" && filePath.startsWith(prefix),
        );
        const hasChildDir = [...store.dirs].some((dir) => dir.startsWith(prefix));
        if (hasChildFile || hasChildDir) {
          return err(400, "invalid_input", "Only empty folders can be deleted.");
        }
        store.dirs.delete(path);
        for (const [filePath, file] of [...store.files.entries()]) {
          if (file.change === "deleted" && filePath.startsWith(prefix)) {
            store.files.delete(filePath);
          }
        }
        return { status: 204 };
      }
      return err(404, "not_found", "File not found.");
    }

    return err(400, "invalid_input", "Unknown file action.");
  }

  function search(ctx: CheckoutContext, query: string, contentSearch: boolean): MockResponse {
    if (!query) {
      return { status: 200, body: { hits: [], truncated: false } satisfies CheckoutSearchResults };
    }
    const store = getStore(ctx);
    const needle = query.toLowerCase();
    const hits: SearchHit[] = [];
    let truncated = false;
    const paths = [...store.files.keys()].sort();

    for (const path of paths) {
      const file = store.files.get(path)!;
      if (file.change === "deleted") continue;
      if (!contentSearch) {
        if (path.toLowerCase().includes(needle)) {
          if (hits.length >= MAX_HITS) {
            truncated = true;
            break;
          }
          hits.push({ path, line: 0, text: "" });
        }
        continue;
      }
      if (file.binary) continue;
      const lines = file.content.split(/\r?\n/);
      for (let i = 0; i < lines.length; i += 1) {
        const line = lines[i]!;
        if (line.toLowerCase().includes(needle)) {
          if (hits.length >= MAX_HITS) {
            truncated = true;
            break;
          }
          hits.push({ path, line: i + 1, text: line.slice(0, 512) });
        }
      }
      if (truncated) break;
    }

    return { status: 200, body: { hits, truncated } satisfies CheckoutSearchResults };
  }

  function diff(ctx: CheckoutContext, scope: string | null): MockResponse {
    if (scope !== null && scope !== "staged" && scope !== "worktree") {
      return err(400, "invalid_input", "Choose a diff scope.");
    }
    const wantStaged = scope === "staged";
    const store = getStore(ctx);
    const body: FileDiff[] = [];
    for (const [path, file] of store.files) {
      if (!file.change || store.staged.has(path) !== wantStaged) continue;
      const status = file.change === "untracked" ? "added" : file.change;
      const patch =
        status === "renamed"
          ? `rename from ${file.renamedFrom ?? "src/auth/signin.ts"}\nrename to ${path}`
          : status === "conflicted"
            ? `diff --cc ${path}\n++<<<<<<< HEAD\n++local\n++=======\n++incoming\n++>>>>>>> branch`
            : status === "deleted"
              ? "@@ -1 +0,0 @@\n-previous"
              : status === "added"
                ? "@@ -0,0 +1 @@\n+new file"
                : "@@ -1 +1 @@\n-previous\n+updated";
      body.push({
        path,
        status,
        patch,
        additions: status === "deleted" || status === "renamed" ? 0 : 1,
        deletions: status === "modified" || status === "deleted" ? 1 : 0,
      });
    }
    return { status: 200, body };
  }

  function stage(ctx: CheckoutContext, data: Record<string, unknown>): MockResponse {
    if (!ctx.trusted) return err(403, "folder_untrusted", "Trust this folder before making changes.");
    if (ctx.locked) return lockedError(ctx);
    const store = getStore(ctx);
    const filePath = data.path;
    const staged = data.staged;
    if (typeof filePath !== "string" || typeof staged !== "boolean") {
      return err(400, "invalid_input", "Choose a changed file.");
    }
    const found = store.files.get(filePath);
    if (!found || found.change === null) {
      return err(400, "invalid_input", "Choose a changed file.");
    }
    if (staged) store.staged.add(filePath);
    else store.staged.delete(filePath);
    return { status: 204 };
  }

  function reset(): void {
    stores.clear();
  }

  return { tree, readLegacyFile, readContent, saveContent, fileAction, search, diff, stage, reset };
}
