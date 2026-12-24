import type { Approval } from "../../../../generated/Approval";
import type { Thread } from "../../../../generated/Thread";
import type { NeedsItem } from "../model";

/** Generic chat decisions open through the parent. A worker question has its own answer card. */
export function chiefChat(thread: Thread) {
  return ["crew", "subagent", "side"].includes(thread.lifecycle?.relation ?? "")
    ? thread.lifecycle?.parent_thread_id : thread.id;
}

/** Chat owns the decision controls. The Inbox link is read-only and never grants permission. */
export function threadDecisions(threads: Record<string, Thread>, approvals: Approval[], covered?: ReadonlySet<string | undefined>): NeedsItem[] {
  const pending = new Map<string, Approval[]>();
  for (const approval of approvals) {
    if (approval.state !== "pending") continue;
    const list = pending.get(approval.run_id) ?? [];
    list.push(approval);
    pending.set(approval.run_id, list);
  }
  const rows: NeedsItem[] = [];
  for (const thread of Object.values(threads)) {
    const run = thread.active_run;
    if (!run || run.state !== "awaiting_approval" || thread.lifecycle?.archived_at) continue;
    const lead = chiefChat(thread);
    if (!lead) continue;
    for (const approval of pending.get(run.id) ?? [null]) {
      // Compare the source before mapping to a parent shared by other workers.
      if (!approval && covered?.has(thread.id)) continue;
      rows.push({
        id: approval ? `chat-approval:${approval.id}` : `chat-input:${run.id}`,
        kind: approval ? "approval" : "questions", thread: lead, project: thread.project_id,
        ref: approval?.id ?? run.id, from: thread.title, title: approval?.summary || "Input needed in Chat",
        risk: null, undo: null, since: Date.parse(approval?.created_at ?? run.started_at) || null,
        cost: "The run is waiting for your response.",
        actions: [{ key: "open-thread", label: "Open thread", primary: true }],
      });
    }
  }
  return rows;
}
