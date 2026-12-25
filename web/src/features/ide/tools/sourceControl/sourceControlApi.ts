import { request } from "../../../../api/client";
import type { BranchInfo, GitAction, GitActionResult, Project } from "../../../../api/types";
import type { ExplorerWorktree } from "../../../../generated/ExplorerWorktree";
import type { FileDiff } from "../../../../generated/FileDiff";
import type { ProjectPull } from "../../../../generated/ProjectPull";
import type { VcsStatus } from "../../../../generated/VcsStatus";
import { canRevert, hunksOf, isBinaryPatch, numberRows, parsePatch, revertedContent, type Hunk } from "../../../../product/diff";
import { dirty, type CodeSession } from "../../session/codeSession";

const q = encodeURIComponent;

export type DiffScope = "staged" | "worktree";

/** Typed Source Control API calls using existing backend project and thread SCM routes. */
export const sourceControlApi = {
  initProjectGit: (projectId: string) =>
    request<Project>("POST", `/api/projects/${q(projectId)}/git/init`),

  pullProject: (projectId: string) =>
    request<ProjectPull>("POST", `/api/projects/${q(projectId)}/pull`),

  listBranches: (threadId: string, repoId?: string, signal?: AbortSignal) =>
    request<BranchInfo[]>(
      "GET",
      `/api/threads/${q(threadId)}/branches${repoId === undefined ? "" : `?repo_id=${q(repoId)}`}`,
      undefined,
      signal,
    ),

  createBranch: (threadId: string, name: string, repoId?: string) =>
    request<void>("POST", `/api/threads/${q(threadId)}/branches`, {
      name,
      ...(repoId === undefined ? {} : { repo_id: repoId }),
    }),

  switchBranch: (threadId: string, name: string, repoId?: string) =>
    request<void>("POST", `/api/threads/${q(threadId)}/branches/switch`, {
      name,
      ...(repoId === undefined ? {} : { repo_id: repoId }),
    }),

  refreshVcsStatus: (threadId: string) =>
    request<VcsStatus>("POST", `/api/threads/${q(threadId)}/vcs/refresh-status`),

  runGitAction: (threadId: string, body: GitAction) =>
    request<GitActionResult>("POST", `/api/threads/${q(threadId)}/git/action`, body),

  unstageHunk: (threadId: string, body: { path: string; patch: string; repo_id?: string }) =>
    request<void>("POST", `/api/threads/${q(threadId)}/diff/unstage`, body),
};

/** Resolve an idle or live thread attached to this checkout so thread-scoped SCM routes can run. */
export function resolveCheckoutThreadId(row: ExplorerWorktree | undefined, preferredThreadId?: string): string | undefined {
  if (preferredThreadId) return preferredThreadId;
  if (!row || !Array.isArray(row.threads)) return undefined;
  const idle = row.threads.find((thread) => Boolean(thread?.id) && !thread.running);
  if (idle?.id) return idle.id;
  const anyThread = row.threads.find((thread) => Boolean(thread?.id));
  return anyThread?.id;
}

/**
 * The changes endpoint may be missing on an older service. Reject unrelated JSON before
 * it reaches either the list, the patch viewer, or a path-based write.
 */
export function checkoutChanges(rows: unknown): FileDiff[] {
  if (!Array.isArray(rows)) throw new Error("Expected a list of changes.");
  const files = new Map<string, FileDiff>();
  for (const file of rows) {
    if (
      !file
      || typeof file.path !== "string"
      || !file.path
      || file.path.includes("\0")
      || file.path.split("/").some((part: string) => part === ".." || part === "." || !part)
      || typeof file.status !== "string"
      || !file.status.trim()
      || typeof file.patch !== "string"
      || !Number.isSafeInteger(file.additions)
      || file.additions < 0
      || !Number.isSafeInteger(file.deletions)
      || file.deletions < 0
    ) {
      throw new Error("The checkout returned an invalid change.");
    }
    // Git may describe one unresolved path as both unmerged and modified.
    const conflict = /^(?:diff --cc |diff --combined |\* Unmerged path )/m.test(file.patch);
    if (conflict) files.set(file.path, { ...file, status: "conflicted" });
    else if (!files.has(file.path)) files.set(file.path, file);
  }
  return Array.from(files.values());
}

export type VcsBadgeKind = "modified" | "added" | "deleted" | "untracked" | "renamed" | "conflicted";

export interface VcsBadgeMeta {
  kind: VcsBadgeKind;
  code: string;
  title: string;
  binary: boolean;
}

export function vcsBadgeFor(file: FileDiff, isWorktree: boolean): VcsBadgeMeta {
  const binary = isBinaryPatch(file.patch);
  if (file.status === "conflicted") {
    return { kind: "conflicted", code: "Conflict", title: "conflicted", binary };
  }
  if (file.status === "untracked" || (isWorktree && file.status === "added")) {
    return { kind: "untracked", code: "U", title: binary ? "untracked (binary)" : "untracked", binary };
  }
  if (file.status === "added" || file.status === "copied") {
    return { kind: "added", code: "A", title: binary ? "added (binary)" : "added", binary };
  }
  if (file.status === "deleted") {
    return { kind: "deleted", code: "D", title: binary ? "deleted (binary)" : "deleted", binary };
  }
  if (file.status === "renamed") {
    return { kind: "renamed", code: "R", title: binary ? "renamed (binary)" : "renamed", binary };
  }
  return { kind: "modified", code: "M", title: binary ? "modified (binary)" : "modified", binary };
}

export function isUntrackedWorktreeFile(file: FileDiff): boolean {
  return file.status === "untracked" || file.status === "added";
}

export function canDiscardWorktreeFile(file: FileDiff): boolean {
  if (file.status === "conflicted") return false;
  if (isUntrackedWorktreeFile(file)) return true;
  if (isBinaryPatch(file.patch)) return false;
  const hunks = hunksOf(numberRows(parsePatch(file.patch)));
  return hunks.length > 0 && hunks.every(canRevert);
}

/** Extract the first failing phase error message, if any, from a GitActionResult. */
export function gitActionFailure(result: GitActionResult): string | null {
  const failed = result.phases.find((phase) => !phase.ok);
  if (!failed) return null;
  return failed.message?.trim() || `${failed.name} failed.`;
}

/** Bump checkout version to trigger list/gutter refreshes WITHOUT clearing the open diff viewer. */
export function bumpSessionVersion(session: CodeSession): void {
  session.store.setState((state) => ({ version: state.version + 1, error: "" }));
}

/** Revert a single working-tree hunk through the checkout revision-checked file save route. */
export async function revertWorktreeHunk(
  session: CodeSession,
  path: string,
  hunk: Hunk,
): Promise<{ before: string; revision: string }> {
  const openDoc = session.find(path);
  if (openDoc && (dirty(openDoc) || openDoc.saving)) {
    throw new Error("Save or discard unsaved editor edits in this file first.");
  }
  const disk = await session.api.read(path, undefined, true);
  if (disk.binary || disk.truncated || disk.read_only) {
    throw new Error("This file cannot be reverted from the diff viewer.");
  }
  const next = revertedContent(disk.content, hunk);
  if (next === null) {
    throw new Error("This file changed on disk since the diff was loaded. Refresh and try again.");
  }
  const saved = await session.api.save({ path, content: next, base_revision: disk.revision });
  const live = session.find(path);
  if (live && !dirty(live) && !live.saving) {
    session.update(path, { file: saved, text: saved.content, conflict: undefined, conflictKind: undefined });
  }
  return { before: disk.content, revision: saved.revision };
}

/** Undo a recently reverted working-tree hunk if the file on disk still matches the revert revision. */
export async function undoRevertedHunk(
  session: CodeSession,
  path: string,
  before: string,
  revision: string,
): Promise<void> {
  const openDoc = session.find(path);
  if (openDoc && (dirty(openDoc) || openDoc.saving)) {
    throw new Error("Save or discard unsaved editor edits before undoing the revert.");
  }
  const saved = await session.api.save({ path, content: before, base_revision: revision });
  const live = session.find(path);
  if (live && !dirty(live) && !live.saving) {
    session.update(path, { file: saved, text: saved.content, conflict: undefined, conflictKind: undefined });
  }
}

/**
 * Discard working-tree edits for one file:
 * - Untracked files are deleted via checkout `fileAction("delete")`.
 * - Tracked modified/deleted text files are reverted hunk-by-hunk (bottom to top) via revision-checked `save`.
 */
export async function discardWorktreeFile(session: CodeSession, file: FileDiff): Promise<void> {
  const openDoc = session.find(file.path);
  if (openDoc && (dirty(openDoc) || openDoc.saving)) {
    throw new Error("Save or close unsaved editor edits in this file before discarding Git changes.");
  }
  if (isUntrackedWorktreeFile(file)) {
    await session.api.fileAction({ action: "delete", path: file.path });
    const live = session.find(file.path);
    if (live && !dirty(live) && !live.saving) session.close(file.path, false);
    return;
  }
  if (isBinaryPatch(file.patch) || file.status === "conflicted") {
    throw new Error("Binary or conflicted files must be discarded from the terminal.");
  }
  const hunks = hunksOf(numberRows(parsePatch(file.patch)));
  if (hunks.length === 0 || !hunks.every(canRevert)) {
    throw new Error("This change cannot be safely reverted here. Use the terminal to restore it.");
  }

  let content = "";
  let baseRevision: string | null = null;
  if (file.status !== "deleted") {
    const disk = await session.api.read(file.path, undefined, true);
    if (disk.binary || disk.truncated || disk.read_only) {
      throw new Error("This file cannot be reverted here.");
    }
    content = disk.content;
    baseRevision = disk.revision;
  }

  // Apply hunks from bottom to top so earlier hunk line numbers stay valid across the file.
  let next = content;
  for (let i = hunks.length - 1; i >= 0; i -= 1) {
    const updated = revertedContent(next, hunks[i]!);
    if (updated === null) {
      throw new Error("The file changed on disk since this diff was read. Refresh and try again.");
    }
    next = updated;
  }

  const saved = await session.api.save({ path: file.path, content: next, base_revision: baseRevision });
  const live = session.find(file.path);
  if (live && !dirty(live) && !live.saving) {
    session.update(file.path, { file: saved, text: saved.content, conflict: undefined, conflictKind: undefined });
  }
}
