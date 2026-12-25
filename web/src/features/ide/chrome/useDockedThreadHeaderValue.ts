import { useMemo } from "react";
import type { DockedThreadHeaderState } from "../../../product/shell/dockedThreadHeader";
import { useWorkspace } from "../../../product/state/workspace";
import { useIdeMode } from "../ideModeStore";
import { formatFileContextLabel } from "./chromeTypes";

export function useDockedThreadHeaderValue({
  integratedIde,
  dockedThreadId,
  narrowIde,
}: {
  integratedIde: boolean;
  dockedThreadId: string | null;
  narrowIde: boolean;
}): DockedThreadHeaderState | null {
  const ideProjectId = useIdeMode((state) => state.chrome?.projectId ?? null);
  const ideActiveFile = useIdeMode((state) => state.chrome?.activeFile ?? null);
  const dockedThread = useWorkspace((state) => (dockedThreadId ? state.threads[dockedThreadId] : undefined));
  return useMemo<DockedThreadHeaderState | null>(() => {
    if (!integratedIde || !dockedThreadId) return null;
    const threadArchived = Boolean(dockedThread?.lifecycle?.archived_at);
    const threadUsable = Boolean(dockedThread && !dockedThread.scratch && !dockedThread.project_removed && !threadArchived);
    const projectMatches = !ideProjectId || !dockedThread || dockedThread.project_id === ideProjectId;
    const canFix = Boolean(ideActiveFile && threadUsable && projectMatches);
    const fixTitle = !dockedThread
      ? "Open a thread in this pane to attach code"
      : threadArchived
        ? "Archived threads can’t receive code"
        : !threadUsable
          ? "This thread can’t receive code"
          : !projectMatches
            ? "Open a thread in this project to attach code"
            : !ideActiveFile
              ? "Open a file in Code first"
              : `Fix with Orbyn (${formatFileContextLabel(ideActiveFile) ?? ideActiveFile.path})`;
    return {
      active: true,
      narrow: narrowIde,
      hasActiveFile: Boolean(ideActiveFile),
      fileLabel: formatFileContextLabel(ideActiveFile),
      filePath: ideActiveFile?.path ?? null,
      canFix,
      fixTitle,
      onFix() {
        if (!canFix) return;
        const chrome = useIdeMode.getState().chrome;
        const activeFile = chrome?.activeFile;
        const live = chrome?.readSelection();
        if (!activeFile || !live) return;
        void import("../tools/useFileHandoff").then(({ sendSelectionToThread }) => {
          sendSelectionToThread(dockedThreadId, {
            path: live.path,
            selection: live.selection,
            repoId: activeFile.repoId,
            repoName: activeFile.repoName,
            switchToChat: false,
          });
          requestAnimationFrame(() => {
            document.querySelector<HTMLTextAreaElement>(".ide-thread-pane .composer textarea")?.focus();
          });
        });
      },
      onClose() {
        useIdeMode.getState().setThreadDock("hidden");
      },
    };
  }, [integratedIde, dockedThreadId, dockedThread, ideProjectId, ideActiveFile, narrowIde]);
}
