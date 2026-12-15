import { useMemo, type ReactNode } from "react";
import { fileLinkTarget } from "../../../lib/links";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { MarkdownSourceContext } from "../../content";
import { useIdeMode } from "../../ide";

/** Resolve the message's own checkout, never whichever project is now selected in Code. */
export function openChatSource(threadId: string | null, path: string, line: number | null, raw = path, repoId?: string) {
  const thread = threadId ? useWorkspace.getState().threads[threadId] : null;
  const unavailable = () => useUi.getState().pushToast("This file’s checkout is unavailable. Reopen its folder in Code.");
  if (!thread?.project_id || thread.project_removed || thread.scratch || !thread.cwd.trim()) return unavailable();
  const relative = /^(?:[\\/]|[a-z]:)/i.test(path) ? fileLinkTarget(path, thread.cwd)?.path : path;
  if (!relative || /^(?:[\\/]|[a-z]:)/i.test(relative) || relative.split(/[\\/]/).includes("..")) return unavailable();
  const suffix = line === null ? null : /(?:#L\d+C|:\d+:)(\d+)$/.exec(raw);
  const column = suffix ? Number(suffix[1]) : null;
  if (column !== null && (!Number.isSafeInteger(column) || column < 1)) return unavailable();
  void useIdeMode.getState().openInIde({
    project_id: thread.project_id,
    path: relative,
    line,
    column,
    switch_to_ide: true,
    ...(repoId ? { repoId } : { worktreePath: thread.cwd }),
  }).catch(unavailable);
}

export function ChatSourceLinks({ threadId, children }: { threadId: string | null; children: ReactNode }) {
  const source = useMemo(() => ({ threadId, open: openChatSource }), [threadId]);
  return <MarkdownSourceContext.Provider value={source}>{children}</MarkdownSourceContext.Provider>;
}
