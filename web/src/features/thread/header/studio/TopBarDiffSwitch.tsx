import { useMemo } from "react";
import { useFocusView } from "../../../../product/shell/focusView";
import { useThreadLogs } from "../../../../product/state/threadLogs";
import { useUi } from "../../../../product/state/ui";
import type { DiffSummaryItem } from "../../../../product/timeline/types";

interface DiffCounts {
  additions: number;
  deletions: number;
}

/** Reads the latest live diff counts recorded in the thread's timeline log, if any. */
export function latestDiffCounts(items: readonly { kind: string }[] | undefined): DiffCounts | null {
  if (!items || items.length === 0) return null;
  for (let index = items.length - 1; index >= 0; index -= 1) {
    const item = items[index];
    if (!item || item.kind !== "diff") continue;
    const files = (item as DiffSummaryItem).files;
    if (!files || files.length === 0) return null;
    let additions = 0;
    let deletions = 0;
    for (const file of files) {
      additions += file.additions ?? 0;
      deletions += file.deletions ?? 0;
    }
    return additions > 0 || deletions > 0 ? { additions, deletions } : null;
  }
  return null;
}

/**
 * Inline `Chat | Diff` segmented toggle in the ThreadTopBar.
 * Controls the real Orbyn Diff panel tab and reflects live diff counts when available.
 */
export function TopBarDiffSwitch({ threadId }: { threadId: string }) {
  const panelOpen = useUi((state) => state.panelOpen);
  const panelTab = useUi((state) => state.panelTab);
  const openPanelTab = useUi((state) => state.openPanelTab);
  const closePanel = useUi((state) => state.closePanel);
  const focused = useFocusView((state) => state.threadId === threadId);
  const items = useThreadLogs((state) => state.logs[threadId]?.items);

  const counts = useMemo(() => latestDiffCounts(items), [items]);
  const diffActive = panelOpen && !focused && panelTab === "diff";
  const chatActive = !diffActive;

  return (
    <div className="studio-diff-switch" role="group" aria-label="Workspace view" data-studio-diff-switch>
      <button
        type="button"
        className="studio-diff-seg"
        aria-pressed={chatActive}
        data-active={chatActive ? "true" : undefined}
        onClick={() => {
          if (diffActive) closePanel();
        }}
      >
        Chat
      </button>
      <button
        type="button"
        className="studio-diff-seg"
        aria-pressed={diffActive}
        data-active={diffActive ? "true" : undefined}
        aria-description={counts ? `+${counts.additions} additions, -${counts.deletions} deletions` : undefined}
        title={counts ? `Diff (+${counts.additions} -${counts.deletions})` : "Show diff"}
        onClick={() => {
          if (focused) useFocusView.getState().leave();
          if (!diffActive) openPanelTab("diff");
        }}
      >
        <span>Diff</span>
        {counts ? (
          <span className="studio-diff-counts" aria-hidden="true">
            <span className="studio-diff-add">+{counts.additions}</span>
            <span className="studio-diff-del">-{counts.deletions}</span>
          </span>
        ) : null}
      </button>
    </div>
  );
}
