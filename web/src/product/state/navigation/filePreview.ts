import { createContext, useContext, useLayoutEffect } from "react";
import type { ExplorerWorktree } from "../../../generated/ExplorerWorktree";
import { worktreePurpose } from "../draftStore";
import { isFileTab, parseFileTab, type FileTabId, type RightTab } from "../ui";

export interface PreviewScope {
  projectId: string;
  /** Null identifies the primary checkout. A linked checkout must be an explicit reuse. */
  reuse: string | null;
}

export const DraftPreviewScope = createContext<((scope: PreviewScope | null) => void) | null>(null);

/** The mounted draft knows the effective project, including an unsent draft restored from another address. */
export function useDraftPreviewScope(projectId: string | null, worktree: string | null, reused: string | null) {
  const publish = useContext(DraftPreviewScope);
  useLayoutEffect(() => {
    if (!publish) return;
    publish(projectId && (worktree === null || (worktree && worktree === reused)) ? { projectId, reuse: worktree } : null);
    return () => publish(null);
  }, [publish, projectId, worktree, reused]);
}

/** Filtering is a projection. It never closes a hidden tab, touches a buffer, or rewrites saved layout. */
export function previewFiles(order: readonly RightTab[], scope: PreviewScope, rows: readonly ExplorerWorktree[]): FileTabId[] {
  const matching = rows.filter((row) => scope.reuse === null ? row.is_main
    : !row.is_main && worktreePurpose(row.path) === scope.reuse);
  const checkout = matching.length === 1 ? matching[0] : null;
  if (!checkout || checkout.read_only_reason === "missing" || !checkout.id) return [];
  return order.filter(isFileTab).filter((id) => {
    const target = parseFileTab(id);
    return target?.kind === "explorer" && !target.repoId && target.projectId === scope.projectId
      && target.worktreeId === checkout.id && !!target.path;
  });
}
