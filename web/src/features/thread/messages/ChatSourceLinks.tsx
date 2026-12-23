import { useCallback, useMemo, useState, type ReactNode } from "react";
import { fileLinkTarget } from "../../../lib/links";
import { taskCheckout } from "../../../product/projects/taskCheckout";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { MarkdownSourceContext } from "../../content";
import { api } from "../api";
import { effectiveMode, useIdeMode } from "../../ide";
import { reposApi } from "../../repos";
import { FileLinkPreviewDialog, type FileLinkPreviewTarget } from "./preview/FileLinkPreviewDialog";

let pending: AbortController | null = null;

/** Resolve the message's own checkout, including a worker displayed inside its parent chat. */
export async function openChatSource(threadId: string | null, path: string, line: number | null, raw = path, repoId?: string) {
  pending?.abort();
  const thread = threadId ? useWorkspace.getState().threads[threadId] : null;
  const unavailable = () => useUi.getState().pushToast("This file’s checkout is unavailable. Reopen its folder in Code.");
  const outside = () => useUi.getState().pushToast("That path is outside this checkout.");
  if (!thread?.project_id || thread.project_removed || thread.scratch || !thread.cwd.trim()) return unavailable();
  const absolute = /^(?:[\\/]|[a-z]:)/i;
  const relative = absolute.test(path) ? fileLinkTarget(path, thread.cwd)?.path : path;
  if (!relative || absolute.test(relative) || relative.split(/[\\/]/).includes("..")) return outside();
  const suffix = line === null ? null : /(?:#L\d+C|:\d+:)(\d+)$/.exec(raw);
  const column = suffix ? Number(suffix[1]) : null;
  if (column !== null && (!Number.isSafeInteger(column) || column < 1)) return unavailable();

  const lookup = new AbortController();
  pending = lookup;
  const hash = window.location.hash;
  const cancel = () => lookup.abort();
  window.addEventListener("hashchange", cancel);
  // Don't navigate away from a new interaction while a Chat link is still resolving.
  for (const type of ["pointerdown", "keydown", "input"]) {
    document.addEventListener(type, cancel, { capture: true, signal: lookup.signal });
  }
  const stop = useIdeMode.subscribe((next, previous) => {
    if (next.localMode !== previous.localMode || next.location !== previous.location ||
        effectiveMode(next) !== effectiveMode(previous)) cancel();
  });
  const current = () => {
    const latest = useWorkspace.getState().threads[thread.id];
    return !lookup.signal.aborted && hash === window.location.hash && latest?.cwd === thread.cwd
      && latest.project_id === thread.project_id && !latest.project_removed && !latest.scratch;
  };
  try {
    const resolved = await api.resolveThreadPath(thread.id, {
      cwd: thread.cwd, path: relative, basis: "thread", ...(repoId ? { repo_id: repoId } : {}),
    }, lookup.signal);
    if (!current()) return;
    if (resolved.cwd !== thread.cwd || (repoId && resolved.repo_id !== repoId)) return unavailable();
    const target = resolved.checkout_path;
    if (!target || absolute.test(target) || target.split(/[\\/]/).includes("..")) return outside();
    let worktreePath = thread.cwd;
    if (resolved.repo_id !== undefined) {
      if (!resolved.repo_id) return unavailable();
      // The native bridge can only name a project and a relative file, not a task checkout.
      const unsupported = () => useUi.getState().pushToast("The native editor can’t open links to task checkouts. Open the file from its task folder.");
      if (useIdeMode.getState().status?.available) return unsupported();
      const folder = await reposApi().taskFolder(thread.id, lookup.signal);
      if (!current()) return;
      if (useIdeMode.getState().status?.available) return unsupported();
      const checkout = taskCheckout(folder, thread.cwd, resolved.repo_id);
      if (!checkout) return unavailable();
      worktreePath = checkout.path;
    }
    stop();
    await useIdeMode.getState().openInIde({
      project_id: thread.project_id, path: target, line, column, switch_to_ide: true,
      worktreePath, ...(resolved.repo_id && resolved.repo_id !== thread.project_id ? { repoId: resolved.repo_id } : {}),
    });
  } catch {
    if (current()) unavailable();
  } finally {
    stop();
    lookup.abort();
    window.removeEventListener("hashchange", cancel);
    if (pending === lookup) pending = null;
  }
}

export function ChatSourceLinks({ threadId, children }: { threadId: string | null; children: ReactNode }) {
  const [preview, setPreview] = useState<FileLinkPreviewTarget | null>(null);
  const openPreview = useCallback(
    (sourceThreadId: string | null, path: string, line: number | null, raw = path, repoId?: string) => {
      setPreview({ threadId: sourceThreadId, path, line, raw, repoId });
    },
    [],
  );
  const closePreview = useCallback(() => setPreview(null), []);
  const source = useMemo(() => ({ threadId, open: openPreview }), [threadId, openPreview]);
  return (
    <MarkdownSourceContext.Provider value={source}>
      {children}
      {preview ? (
        <FileLinkPreviewDialog
          target={preview}
          onClose={closePreview}
          onOpenInEditor={() => {
            void openChatSource(preview.threadId, preview.path, preview.line, preview.raw, preview.repoId);
          }}
        />
      ) : null}
    </MarkdownSourceContext.Provider>
  );
}
