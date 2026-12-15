import { createContext, useContext, useMemo, useState, type ReactNode } from "react";
import { useWorkspace } from "../../../product/state/workspace";
import type { ThreadItem } from "../../../product/timeline/types";
import { transcriptFor } from "../timeline/transcriptRegistry";
import { rowWhere } from "../view/threadSearch";

type Queue = {
  current: string;
  total: number;
  show(id: string): void;
  next(): void;
};
const ApprovalQueueContext = createContext<Queue | null>(null);
export const useApprovalQueue = () => useContext(ApprovalQueueContext);

/** Leave each request at its original timeline anchor, with just one expanded decision. */
export function ApprovalQueue({ threadId, items, children }: {
  threadId: string;
  items: readonly ThreadItem[];
  children: ReactNode;
}) {
  const receipts = useWorkspace((state) => state.receipts);
  const live = useWorkspace((state) => state.approvals.data);
  const [selected, setSelected] = useState<string | null>(null);
  const queue = useMemo(() => {
    const pending = new Set<string>();
    for (const item of items) {
      if (item.kind !== "approval" || item.approval.thread_id !== threadId) continue;
      const { id } = item.approval;
      const resolved = live?.find((entry) => entry.id === id) ?? receipts[id] ?? item.approval;
      if (resolved.state === "pending") pending.add(id);
    }
    const ids = [...pending];
    if (ids.length < 2) return null;
    const current = selected && pending.has(selected) ? selected : ids[0]!;
    const show = (id: string) => {
      if (!pending.has(id)) return;
      setSelected(id);
      const transcript = transcriptFor(threadId);
      if (!transcript) return;
      const index = rowWhere(transcript.entries(), (item) => item.kind === "approval" && item.approval.id === id);
      if (index < 0) return;
      void transcript.reveal(index, "center").then((row) => {
        row?.querySelector<HTMLElement>(".approval[data-pending]")?.focus({ preventScroll: true });
      });
    };
    return { current, total: ids.length, show, next: () => show(ids[(ids.indexOf(current) + 1) % ids.length]!) };
  }, [threadId, items, live, receipts, selected]);
  return <ApprovalQueueContext.Provider value={queue}>{children}</ApprovalQueueContext.Provider>;
}
