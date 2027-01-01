import { create } from "zustand";
import type { Project } from "../../../api/types";
import type { CodeRoot } from "../api";
import { hasEdits } from "./codeRecovery";
import { rootKey, type Document } from "./codeTypes";

export type OrphanedReason = "project_removed" | "worktree_removed";
export interface OrphanedDraft { id: string; root: CodeRoot; path: string; text: string; reason: OrphanedReason; restoring: boolean; capturedAt: number; }
interface OrphanableSession { root: CodeRoot; store: { getState(): { docs: Document[] } }; restoringDrafts(): Document[]; }

export const useOrphanedDrafts = create<{ drafts: OrphanedDraft[] }>(() => ({ drafts: [] }));
export const orphanedDrafts = (): OrphanedDraft[] => useOrphanedDrafts.getState().drafts;

/** Capture dirty, saving, or restoring drafts strictly in memory when a session is pruned. */
export function preserveOrphanedSession(session: OrphanableSession, reason: OrphanedReason): void {
  const prefix = rootKey(session.root);
  const capturedAt = Date.now();
  const captured = new Map<string, OrphanedDraft>();
  const record = (doc: Document, restoring: boolean) => {
    const id = `${prefix}::${doc.file.path}`;
    if (!captured.has(id)) captured.set(id, { id, root: session.root, path: doc.file.path, text: doc.text, reason, restoring, capturedAt });
  };
  for (const doc of session.store.getState().docs) if (hasEdits(doc) || doc.saving) record(doc, false);
  for (const doc of session.restoringDrafts()) record(doc, true);
  if (captured.size === 0) return;
  useOrphanedDrafts.setState(state => ({ drafts: [...state.drafts.filter(d => !captured.has(d.id)), ...captured.values()] }));
}

export const discardOrphanedDraft = (id: string) => useOrphanedDrafts.setState(s => ({ drafts: s.drafts.filter(d => d.id !== id) }));
export const discardOrphanedDrafts = (ids: readonly string[]) => {
  const drop = new Set(ids);
  useOrphanedDrafts.setState(s => ({ drafts: s.drafts.filter(d => !drop.has(d.id)) }));
};
export function restoreOrphanedDrafts(drafts: readonly OrphanedDraft[]): void {
  if (drafts.length === 0) return;
  useOrphanedDrafts.setState(s => {
    const existing = new Set(s.drafts.map(d => d.id));
    const missing = drafts.filter(d => !existing.has(d.id));
    return missing.length ? { drafts: [...missing, ...s.drafts] } : s;
  });
}
export const clearOrphanedDrafts = () => useOrphanedDrafts.setState({ drafts: [] });

export type ProjectNameLookup = string | ((projectId: string) => string) | readonly Project[] | null | undefined;
export function resolveOrphanedProjectName(projectId: string, projectName?: ProjectNameLookup): string {
  if (typeof projectName === "string") return projectName;
  if (typeof projectName === "function") return projectName(projectId);
  return projectName?.find(row => row.id === projectId)?.name ?? projectId;
}
export const formatOrphanedDraftsText = (drafts: readonly OrphanedDraft[], projectName?: ProjectNameLookup) =>
  drafts.map(d => `=== ${d.path} (${resolveOrphanedProjectName(d.root.projectId, projectName)} · ${d.root.worktreeId} · rev ${d.root.revision.slice(0, 8)}) ===\n${d.text}`).join("\n\n");
export async function copyDraftText(text: string): Promise<boolean> {
  try { await navigator.clipboard.writeText(text); return true; } catch { return false; }
}
export function downloadDraftText(text: string, filename: string): boolean {
  try {
    const url = URL.createObjectURL(new Blob([text], { type: "text/plain;charset=utf-8" }));
    const link = document.createElement("a");
    link.href = url; link.download = filename;
    document.body.append(link); link.click(); link.remove();
    window.setTimeout(() => URL.revokeObjectURL(url), 1000);
    return true;
  } catch { return false; }
}
