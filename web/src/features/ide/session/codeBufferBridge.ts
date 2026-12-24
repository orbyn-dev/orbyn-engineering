import type { FileContent } from "../../../api/types";
import {
  clearStagedBuffer,
  consumeDirectoryIntent,
  hasExternalDirtyBuffers,
  hasStagedBuffer,
  listDirtyBuffers,
  matchesCheckoutIdentity,
  normalizeBufferPath,
  takeStagedBuffer,
  type ExternalDirtyBuffer,
} from "../../../product/state/navigation/codeBufferBridge";
import { useExplorer } from "../../workspace";
import type { CodeRoot } from "../api";
import type { Document } from "./codeTypes";

export {
  STAGED_HANDOFF_TTL_MS,
  bufferKey,
  clearStagedBuffer,
  hasExternalDirtyBuffers,
  hasStagedBuffer,
  listDirtyBuffers,
  matchesCheckoutIdentity,
  normalizeBufferPath,
  normalizeCheckoutPath,
  registerDirtyBuffer,
  resetCodeBufferBridge,
  stageBufferHandoff,
  stageDirectoryIntent,
  subscribeDirtyBuffers,
  unregisterDirtyBuffer,
  type BufferIdentity,
  type ExternalBufferSource,
  type ExternalDirtyBuffer,
  type StagedBufferHandoff,
} from "../../../product/state/navigation/codeBufferBridge";

function rootWithPath(root: CodeRoot) {
  const worktreePath = useExplorer
    .getState()
    .worktrees[root.projectId]?.data?.worktrees.find((row) => row.id === root.worktreeId)?.path;
  return {
    projectId: root.projectId,
    repoId: root.repoId,
    worktreeId: root.worktreeId,
    ...(worktreePath ? { worktreePath } : {}),
  };
}

/** Compute all Explorer folder prefixes to expand for a target directory path. */
export function folderPrefixesFor(path: string): string[] {
  const clean = normalizeBufferPath(path);
  if (!clean || clean === ".") return [];
  const parts = clean.split("/").filter(Boolean);
  return parts.map((_, index) => parts.slice(0, index + 1).join("/"));
}

/** Returns folder prefixes to expand when `path` is a directory-open request rather than a file. */
export function resolveDirectoryOpen(root: CodeRoot, path: string): string[] | null {
  const clean = normalizeBufferPath(path);
  const intended = consumeDirectoryIntent(rootWithPath(root), clean || ".");
  if (!intended && clean !== "." && clean !== "") return null;
  return folderPrefixesFor(clean);
}

/** Returns true when a non-expired staged draft is pending for this checkout and file path. */
export function hasStagedBufferForRoot(root: CodeRoot, path: string): boolean {
  return hasStagedBuffer(rootWithPath(root), path);
}

/** Clear any pending staged draft for this checkout and file path, matching by id or path. */
export function clearStagedBufferForRoot(root: CodeRoot, path: string): void {
  clearStagedBuffer({ ...rootWithPath(root), path });
}

/**
 * Consume any staged draft targeting a document that is already dirty or saving in Code so the
 * staged entry is never left stranded. If contents differ, surfaces a notice while keeping both
 * copies intact; if identical, clears the duplicate source panel draft cleanly.
 */
export function resolveStagedOnDirtyDoc(root: CodeRoot, doc: Document): string | null {
  const staged = takeStagedBuffer(rootWithPath(root), doc.file.path);
  if (!staged) return null;
  if (staged.text === doc.text) {
    staged.onTransferred?.();
    return null;
  }
  return doc.saving
    ? `${doc.file.path} is currently saving in Code. Your panel draft was kept in the panel.`
    : `${doc.file.path} already has unsaved edits in Code. Save or discard one copy before transferring.`;
}

/** Seed a Code document from a staged dirty draft transferred from FileEditor/FileViewer. */
export function applyStagedBufferToFile(
  root: CodeRoot,
  file: FileContent,
): Partial<Document> | null {
  const staged = takeStagedBuffer(rootWithPath(root), file.path);
  if (!staged) return null;
  if (file.binary || file.truncated) return null;
  staged.onTransferred?.();
  const changed = Boolean(staged.revision) && staged.revision !== file.revision && staged.text !== file.content;
  return {
    text: staged.text,
    pinned: true,
    conflict: changed ? file : undefined,
    conflictKind: changed ? "changed_on_disk" : undefined,
    recoveryBase: changed ? staged.revision ?? undefined : undefined,
  };
}

/**
 * Filter external dirty buffers that are not already represented by an open CodeSession change,
 * requiring the checkout identity (`worktreeId` or normalized `worktreePath`) to match as well.
 */
export function uniqueExternalDirtyBuffers(
  codeChanges: ReadonlyArray<{ session: { root: CodeRoot }; doc: Document }>,
): ExternalDirtyBuffer[] {
  const indexed = codeChanges.map(({ session, doc }) => ({
    root: rootWithPath(session.root),
    path: normalizeBufferPath(doc.file.path),
  }));
  return listDirtyBuffers().filter((buffer) => {
    const bufferPath = normalizeBufferPath(buffer.path);
    const bufferRepo = buffer.repoId ?? "";
    return !indexed.some(
      (entry) =>
        entry.root.projectId === buffer.projectId &&
        (entry.root.repoId ?? "") === bufferRepo &&
        entry.path === bufferPath &&
        matchesCheckoutIdentity(entry.root, buffer),
    );
  });
}

export function hasAnyExternalDirtyBuffers(): boolean {
  return hasExternalDirtyBuffers();
}
