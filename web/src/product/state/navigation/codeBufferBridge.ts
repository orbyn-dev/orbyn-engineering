/**
 * Shared dirty-buffer registry and handoff bridge between Chat/Panel editors (`FileEditor`,
 * `FileBody`) and Code mode (`codeSession`). Lives in `product/state/navigation` so `panels`,
 * `ide`, `thread`, and `app/shell/quit` can share it with zero feature cycles.
 */
import type { OpenCodeLocation } from "./codeNavigation";

export const STAGED_HANDOFF_TTL_MS = 60_000;

export interface BufferIdentity {
  projectId: string;
  repoId?: string;
  worktreeId?: string;
  worktreePath?: string;
  path: string;
}

export interface StagedBufferHandoff extends BufferIdentity {
  text: string;
  saved: string;
  revision: string | null;
  onTransferred?(): void;
}

export interface ConsumedStagedBuffer {
  text: string;
  saved: string;
  revision: string | null;
  onTransferred?(): void;
}

export type ExternalBufferSource = "file-editor" | "file-viewer";

export interface ExternalDirtyBuffer extends BufferIdentity {
  id: string;
  source: ExternalBufferSource;
  text: string;
  saved: string;
  revision: string | null;
  saving: boolean;
  save(): Promise<boolean>;
  discard(): void;
  restore(snapshot: { text: string; saved: string; revision: string | null }): void;
}

export function normalizeBufferPath(path: string): string {
  return path.replaceAll("\\", "/").replace(/^\.\//, "").replace(/^\/+/, "").replace(/\/+$/, "");
}

export function normalizeCheckoutPath(path: string | undefined): string {
  if (!path) return "";
  const cleaned = path.replaceAll("\\", "/").replace(/\/+$/, "");
  return /^(?:[a-z]:|\/\/)/i.test(cleaned) ? cleaned.toLowerCase() : cleaned;
}

export function checkoutScopeKey(id: { worktreeId?: string; worktreePath?: string }): string {
  if (id.worktreeId) return `id:${id.worktreeId}`;
  const normalizedPath = normalizeCheckoutPath(id.worktreePath);
  if (normalizedPath) return `path:${normalizedPath}`;
  return "";
}

/**
 * Compare two checkout scopes strictly: when both sides name a worktreeId, they must match;
 * otherwise normalized worktreePaths must match; never match an unrelated checkout when one side
 * has a worktreeId and the other only has an unmatched or absent checkout scope.
 */
export function matchesCheckoutIdentity(
  a: { worktreeId?: string; worktreePath?: string },
  b: { worktreeId?: string; worktreePath?: string },
): boolean {
  if (a.worktreeId && b.worktreeId) return a.worktreeId === b.worktreeId;
  const pathA = normalizeCheckoutPath(a.worktreePath);
  const pathB = normalizeCheckoutPath(b.worktreePath);
  if (pathA && pathB) return pathA === pathB;
  const hasA = Boolean(a.worktreeId || pathA);
  const hasB = Boolean(b.worktreeId || pathB);
  return !hasA && !hasB;
}

export function bufferKey(
  id: Pick<BufferIdentity, "projectId" | "repoId" | "worktreeId" | "worktreePath" | "path">,
): string {
  return JSON.stringify([id.projectId, id.repoId ?? "", checkoutScopeKey(id), normalizeBufferPath(id.path)]);
}

interface StoredStagedHandoff extends StagedBufferHandoff {
  stagedAt: number;
}

interface StoredDirectoryIntent {
  projectId: string;
  repoId?: string;
  worktreeId?: string;
  worktreePath?: string;
  path: string;
  stagedAt: number;
}

const stagedHandoffs = new Map<string, StoredStagedHandoff>();
const directoryIntents = new Map<string, StoredDirectoryIntent>();
const dirtyBuffers = new Map<string, ExternalDirtyBuffer>();
const dirtyListeners = new Set<() => void>();

let beforeUnloadBound = false;
const guardUnload = (event: BeforeUnloadEvent) => {
  if (dirtyBuffers.size === 0) return;
  event.preventDefault();
  event.returnValue = "";
};

function syncBeforeUnload() {
  if (typeof window === "undefined") return;
  const shouldGuard = dirtyBuffers.size > 0;
  if (shouldGuard === beforeUnloadBound) return;
  beforeUnloadBound = shouldGuard;
  if (shouldGuard) window.addEventListener("beforeunload", guardUnload);
  else window.removeEventListener("beforeunload", guardUnload);
}

function notifyDirtyListeners() {
  syncBeforeUnload();
  for (const listener of dirtyListeners) listener();
}

function pruneExpired<T extends { stagedAt: number }>(map: Map<string, T>, now: number) {
  for (const [key, entry] of map) {
    if (now - entry.stagedAt > STAGED_HANDOFF_TTL_MS) {
      map.delete(key);
    }
  }
}

function findMatchingStagedKey(
  root: { projectId: string; repoId?: string; worktreeId?: string; worktreePath?: string },
  path: string,
  now: number,
): string | null {
  pruneExpired(stagedHandoffs, now);
  const normalizedPath = normalizeBufferPath(path);
  const repoId = root.repoId ?? "";
  for (const [key, entry] of stagedHandoffs) {
    if (
      entry.projectId === root.projectId &&
      (entry.repoId ?? "") === repoId &&
      entry.path === normalizedPath &&
      matchesCheckoutIdentity(entry, root)
    ) {
      return key;
    }
  }
  return null;
}

/** Stage an unsaved panel buffer scoped to its exact checkout so Code mode seeds the draft on open. */
export function stageBufferHandoff(handoff: StagedBufferHandoff, now = Date.now()): void {
  pruneExpired(stagedHandoffs, now);
  const path = normalizeBufferPath(handoff.path);
  if (!handoff.projectId || !path) return;
  const normalized: StoredStagedHandoff = { ...handoff, path, stagedAt: now };
  stagedHandoffs.set(bufferKey(normalized), normalized);
}

/** Clear a staged handoff (for example if navigation to Code mode fails). */
export function clearStagedBuffer(id: BufferIdentity): void {
  const path = normalizeBufferPath(id.path);
  const repoId = id.repoId ?? "";
  for (const [key, entry] of stagedHandoffs) {
    if (
      entry.projectId === id.projectId &&
      (entry.repoId ?? "") === repoId &&
      entry.path === path &&
      matchesCheckoutIdentity(entry, id)
    ) {
      stagedHandoffs.delete(key);
    }
  }
}

/** Check whether a non-expired staged handoff is waiting for this checkout and file path. */
export function hasStagedBuffer(
  root: { projectId: string; repoId?: string; worktreeId?: string; worktreePath?: string },
  path: string,
  now = Date.now(),
): boolean {
  return findMatchingStagedKey(root, path, now) !== null;
}

/**
 * Consume a staged handoff matching the Code session root and canonical file path.
 * Returns `onTransferred` so the caller only clears the source panel draft once Code accepts it.
 */
export function takeStagedBuffer(
  root: { projectId: string; repoId?: string; worktreeId?: string; worktreePath?: string },
  path: string,
  now = Date.now(),
): ConsumedStagedBuffer | null {
  const key = findMatchingStagedKey(root, path, now);
  if (!key) return null;
  const staged = stagedHandoffs.get(key);
  if (!staged) return null;
  stagedHandoffs.delete(key);
  return {
    text: staged.text,
    saved: staged.saved,
    revision: staged.revision,
    onTransferred: staged.onTransferred,
  };
}

/** Record that a Code navigation target is a folder to expand in Explorer, never a file to read. */
export function stageDirectoryIntent(target: OpenCodeLocation, now = Date.now()): void {
  pruneExpired(directoryIntents, now);
  const projectId = target.project_id ?? "";
  const repoId = target.repoId ?? target.repo_id;
  const worktreeId = target.worktreeId ?? target.worktree_id;
  const worktreePath = target.worktreePath ?? target.worktree_path;
  const path = normalizeBufferPath(target.path) || ".";
  if (!projectId) return;
  const entry: StoredDirectoryIntent = {
    projectId,
    ...(repoId ? { repoId } : {}),
    ...(worktreeId ? { worktreeId } : {}),
    ...(worktreePath ? { worktreePath } : {}),
    path,
    stagedAt: now,
  };
  directoryIntents.set(bufferKey(entry), entry);
}

/** Consume a pending folder-open intent matching this checkout so `codeSession.open` expands Explorer. */
export function consumeDirectoryIntent(
  root: { projectId: string; repoId?: string; worktreeId?: string; worktreePath?: string },
  path: string,
  now = Date.now(),
): boolean {
  pruneExpired(directoryIntents, now);
  const normalizedPath = normalizeBufferPath(path) || ".";
  const repoId = root.repoId ?? "";
  for (const [key, intent] of directoryIntents) {
    if (
      intent.projectId === root.projectId &&
      (intent.repoId ?? "") === repoId &&
      intent.path === normalizedPath &&
      matchesCheckoutIdentity(intent, root)
    ) {
      directoryIntents.delete(key);
      return true;
    }
  }
  return false;
}

export function registerDirtyBuffer(buffer: ExternalDirtyBuffer): void {
  dirtyBuffers.set(buffer.id, { ...buffer, path: normalizeBufferPath(buffer.path) });
  notifyDirtyListeners();
}

export function unregisterDirtyBuffer(id: string): void {
  if (!dirtyBuffers.delete(id)) return;
  notifyDirtyListeners();
}

export function listDirtyBuffers(): ExternalDirtyBuffer[] {
  return Array.from(dirtyBuffers.values());
}

export function hasExternalDirtyBuffers(): boolean {
  return dirtyBuffers.size > 0;
}

export function subscribeDirtyBuffers(listener: () => void): () => void {
  dirtyListeners.add(listener);
  return () => {
    dirtyListeners.delete(listener);
  };
}

/** Test-only cleanup helper. */
export function resetCodeBufferBridge(): void {
  stagedHandoffs.clear();
  directoryIntents.clear();
  dirtyBuffers.clear();
  notifyDirtyListeners();
}
