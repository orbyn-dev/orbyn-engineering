import { api } from "../api";
import { fileLinkTarget } from "../../../lib/links";
import { toFailure } from "../../../lib/useAsync";
import { primaryEditor } from "../../../product/composer/editorPreferences";
import { taskCheckout } from "../../../product/projects/taskCheckout";
import { openCodeLocation, parseFileLocation } from "../../../product/state/navigation/codeNavigation";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { reposApi } from "../../repos";
import { useExplorer } from "../../workspace";

const ABSOLUTE_PATH = /^(?:[\\/]|[a-z]:)/i;
const cleanSlash = (value: string) => value.replaceAll("\\", "/").replace(/\/+$/, "");

/** Safe single folder segment check (no traversal, separators, or control characters). */
function isSafeFolderSegment(name: string | undefined): name is string {
  if (!name) return false;
  // eslint-disable-next-line no-control-regex
  if (/[\u0000-\u001f\u007f]/.test(name)) return false;
  return name !== "." && name !== ".." && !/[\\/]/.test(name);
}

/** Match a checkout path to its Explorer worktree id when loaded, including single-repo worktrees. */
export function matchingThreadWorktreeId(
  projectId: string,
  threadId: string,
  worktreePath: string,
  repoId?: string,
): string | undefined {
  const rows = useExplorer.getState().worktrees[projectId]?.data?.worktrees;
  if (!rows) return undefined;
  const target = cleanSlash(worktreePath);
  const exact = rows.find((row) => cleanSlash(row.path) === target);
  if (exact) return exact.id;
  if (!repoId) {
    const owned = rows.find(
      (row) =>
        row.threads.some((item) => item.id === threadId) &&
        target.startsWith(`${cleanSlash(row.path)}/`),
    );
    if (owned) return owned.id;
  }
  return undefined;
}

/**
 * Resolve the real checkout path for a repository of a thread, using the task-folder API
 * rather than concatenating a display-sanitized `plain(repoName)`.
 */
export async function resolveSecondaryWorktreePath(
  threadId: string,
  cwd: string,
  repoId: string | undefined,
  rawRepoFolder?: string,
): Promise<string> {
  if (!repoId) return cwd;
  try {
    const folder = await reposApi().taskFolder(threadId);
    const checkout = taskCheckout(folder, cwd, repoId);
    if (checkout) return checkout.path;
  } catch {
    // Fall back only when the raw segment is a valid, unsanitized folder name.
  }
  if (cwd && isSafeFolderSegment(rawRepoFolder)) {
    return `${cwd.replace(/[\\/]+$/, "")}/${rawRepoFolder}`;
  }
  return "";
}

/** Opens a path of the thread's checkout, or of the named repository it holds, in the person's external editor. */
export async function openInEditor(threadId: string, path: string, line?: number | null, repoId?: string, signal?: AbortSignal) {
  try {
    const editor = primaryEditor(await api.editors(signal), useUi.getState().preferredEditor);
    if (signal?.aborted) return;
    if (!editor) {
      useUi.getState().pushToast("No external editor is installed.");
      return;
    }
    await api.openInEditor(threadId, {
      path,
      editor: editor.id,
      ...(line ? { line } : {}),
      ...(repoId === undefined ? {} : { repo_id: repoId }),
    });
  } catch (failure) {
    if (signal?.aborted) return;
    useUi.getState().pushToast(`Couldn't open it. ${toFailure(failure).message}`);
  }
}

export interface OpenThreadCodeOptions {
  signal?: AbortSignal;
  line?: number | null;
  endLine?: number | null;
  column?: number | null;
  repoId?: string;
  cwd?: string;
  basis?: "thread" | "repository";
  raw?: string;
  worktreePath?: string;
  worktreeId?: string;
}

/** Opens a thread file directly in Code mode, preserving checkout coordinates and line/column range. */
export async function openThreadFileInCode(
  threadId: string,
  rawPath: string,
  options: OpenThreadCodeOptions = {},
): Promise<void> {
  const thread = useWorkspace.getState().threads[threadId];
  const effectiveCwd = options.cwd ?? thread?.cwd ?? "";
  if (!thread?.project_id || thread.project_removed || thread.scratch || !effectiveCwd.trim()) {
    useUi.getState().pushToast("This file’s checkout is unavailable. Reopen its folder in Code.");
    return;
  }
  const parsed = parseFileLocation(options.raw ?? rawPath, options.line ?? null);
  const pathCandidate = options.raw ? rawPath : parsed.path;
  const relative = ABSOLUTE_PATH.test(pathCandidate)
    ? fileLinkTarget(pathCandidate, effectiveCwd)?.path
    : pathCandidate;
  if (!relative || ABSOLUTE_PATH.test(relative) || relative.split(/[\\/]/).includes("..")) {
    useUi.getState().pushToast("That path is outside this checkout.");
    return;
  }
  const line = options.line ?? parsed.line;
  const endLine = options.endLine ?? parsed.endLine;
  const column = options.column ?? parsed.column;
  try {
    const resolved = await api.resolveThreadPath(threadId, {
      cwd: effectiveCwd,
      path: relative,
      basis: options.basis ?? "thread",
      ...(options.repoId ? { repo_id: options.repoId } : {}),
    }, options.signal);
    if (options.signal?.aborted) return;
    const checkoutPath = resolved.checkout_path;
    if (!checkoutPath) {
      useUi.getState().pushToast("File unavailable in this checkout.");
      return;
    }
    if (
      resolved.cwd !== effectiveCwd ||
      (options.repoId && resolved.repo_id !== undefined && resolved.repo_id !== options.repoId) ||
      ABSOLUTE_PATH.test(checkoutPath) ||
      checkoutPath.split(/[\\/]/).includes("..")
    ) {
      useUi.getState().pushToast("That path is outside this checkout.");
      return;
    }
    const effectiveRepoId =
      resolved.repo_id && resolved.repo_id !== thread.project_id
        ? resolved.repo_id
        : options.repoId && options.repoId !== thread.project_id
          ? options.repoId
          : undefined;
    let worktreePath = options.worktreePath ?? resolved.cwd;
    if (resolved.repo_id !== undefined) {
      const resolvedWorktree = await resolveSecondaryWorktreePath(threadId, resolved.cwd, resolved.repo_id);
      if (resolvedWorktree) worktreePath = resolvedWorktree;
    } else if (effectiveRepoId && !options.worktreePath) {
      const resolvedWorktree = await resolveSecondaryWorktreePath(threadId, resolved.cwd, effectiveRepoId);
      if (resolvedWorktree) worktreePath = resolvedWorktree;
    }
    if (options.signal?.aborted) return;
    const worktreeId =
      options.worktreeId ?? matchingThreadWorktreeId(thread.project_id, threadId, worktreePath, effectiveRepoId);
    await openCodeLocation({
      project_id: thread.project_id,
      path: checkoutPath,
      line: line ?? null,
      ...(endLine != null ? { endLine } : {}),
      column: column ?? null,
      switch_to_ide: true,
      worktreePath,
      ...(worktreeId ? { worktreeId } : {}),
      ...(effectiveRepoId ? { repoId: effectiveRepoId } : {}),
    });
  } catch (failure) {
    if (options.signal?.aborted) return;
    useUi.getState().pushToast(`Couldn't open it. ${toFailure(failure).message}`);
  }
}
