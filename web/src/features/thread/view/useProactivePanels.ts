import { useEffect, useMemo, useRef } from "react";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useUi } from "../../../product/state/ui";
import type { DiffSummaryItem, ThreadItem } from "../../../product/timeline/types";

const PROACTIVE_FILES = 3;
const PROACTIVE_LINES = 50;

/** Runs that already had their chance, so closing the panel or coming back never reopens it. */
const proactiveHandled = new Set<string>();
const lastDiffCache = new WeakMap<readonly ThreadItem[], DiffSummaryItem | undefined>();

function lastDiffItem(items: readonly ThreadItem[] | undefined) {
  if (!items) return undefined;
  if (lastDiffCache.has(items)) return lastDiffCache.get(items);
  const found = items.findLast((item) => item.kind === "diff");
  const diff = found?.kind === "diff" ? found : undefined;
  lastDiffCache.set(items, diff);
  return diff;
}

/** Opens Changes after a turn that touched a lot, unless the setting is off or a panel is up. */
export function useProactivePanels(threadId: string, runId: string | null) {
  const live = useRef(new Set<string>());
  const items = useThreadLogs((state) => state.logs[threadId]?.items);
  const changed = useMemo(() => lastDiffItem(items), [items]);
  useEffect(() => {
    if (runId) live.current.add(runId);
  }, [runId]);
  useEffect(() => {
    if (runId || changed?.kind !== "diff" || !changed.runId || proactiveHandled.has(changed.runId)) return;
    // A fast turn can end before this view sees it run, so one sent from here counts too.
    const sentHere = useThreadLogs.getState().prompts[threadId]?.some((prompt) => prompt.runId === changed.runId);
    if (!sentHere && !live.current.has(changed.runId)) return;
    proactiveHandled.add(changed.runId);
    const ui = useUi.getState();
    if (!ui.proactivePanels || ui.panelOpen === true) return;
    const lines = changed.files.reduce((sum, file) => sum + (file.additions ?? 0) + (file.deletions ?? 0), 0);
    if (changed.files.length >= PROACTIVE_FILES || lines >= PROACTIVE_LINES) ui.togglePanel("diff");
  }, [threadId, runId, changed]);
}
