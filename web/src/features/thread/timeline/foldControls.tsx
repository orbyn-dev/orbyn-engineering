import { useEffect, useRef, type MouseEvent, type RefObject } from "react";
import type { TimelineEntry, WorkItem } from "../../../product/timeline/timeline";
import { Button } from "../../../ui/controls";
import { workSegments } from "../tools/toolCalls";

export const FIND_REVEAL_EVENT = "orbyn:find-reveal";

export function useExpandReveal(hostRef: RefObject<HTMLElement | null>, hiddenCount: number, onReveal: () => void, focusSelector: string, active = true) {
  const onRevealRef = useRef(onReveal);
  onRevealRef.current = onReveal;
  const restoreFocusRef = useRef(false);
  useEffect(() => {
    const element = active ? hostRef.current : null;
    if (!element) return;
    const handle = () => onRevealRef.current();
    element.addEventListener(FIND_REVEAL_EVENT, handle);
    return () => element.removeEventListener(FIND_REVEAL_EVENT, handle);
  }, [hostRef, active]);
  useEffect(() => {
    if (hiddenCount > 0) { restoreFocusRef.current = false; return; }
    if (!restoreFocusRef.current) return;
    restoreFocusRef.current = false;
    hostRef.current?.querySelector<HTMLElement>(focusSelector)?.focus({ preventScroll: true });
  }, [hiddenCount, hostRef, focusSelector]);
  return (event: MouseEvent<HTMLButtonElement>) => {
    if (document.activeElement === event.currentTarget) restoreFocusRef.current = true;
  };
}

export function ShowAllControl({ hiddenCount, onReveal }: { hiddenCount: number; onReveal: (event: MouseEvent<HTMLButtonElement>) => void }) {
  if (hiddenCount <= 0) return null;
  return (
    <Button small tone="quiet" className="fold-show-all" data-find-expand="true" onClick={onReveal}>
      Show all ({hiddenCount} earlier)
    </Button>
  );
}

export function foldTools(entries: readonly TimelineEntry[]): WorkItem[] {
  return entries.flatMap((entry) =>
    entry.kind === "work" ? entry.items : entry.kind === "fold" ? foldTools(entry.entries) : [],
  );
}

/** The open-state ids of a turn's tool groups: a group's own, or the row's when it stands alone. */
export function groupIds(entries: readonly TimelineEntry[]): { ids: string[]; groups: number } {
  let ids: string[] = [];
  let groups = 0;
  for (const entry of entries) {
    if (entry.kind === "fold") {
      const inner = groupIds(entry.entries);
      ids = ids.concat(inner.ids);
      groups += inner.groups;
    } else if (entry.kind === "work") {
      for (const segment of workSegments(entry.items)) {
        if (!("runs" in segment)) continue;
        for (const run of segment.runs) {
          groups += 1;
          ids.push(run.items.length === 1 ? `tool:${run.key}` : `tg:${run.key}`);
        }
      }
    }
  }
  return { ids, groups };
}
