import { api } from "../../../api/client";
import type { LiveTalkerStatus, LiveTalkerStreamEvent } from "../../../api/types";

type Receipt = Extract<LiveTalkerStreamEvent, { type: "chief_handoff" }>;
type Binding = {
  active: boolean; chiefChat: boolean; chiefModel: string | null; status: string;
  sessionId: string | null; threadId: string | null; handoff: Receipt | null;
};
const seen = new WeakMap<Receipt, Set<string>>();

export function acceptsHandoff(s: Binding, event: Receipt): boolean {
  if (!s.active || !s.chiefChat || !s.chiefModel || s.status === "error" ||
      event.session_id !== s.sessionId || event.thread_id !== s.threadId) return false;
  const prev = s.handoff;
  const requests = (prev && seen.get(prev)) ?? new Set<string>();
  if (prev?.request_id === event.request_id) {
    if (prev.queued_message_id !== event.queued_message_id ||
        (prev.run_id && prev.run_id !== event.run_id && event.state !== "unavailable") ||
        ["completed", "cancelled", "failed", "interrupted", "unavailable"].includes(prev.state)) return false;
  } else if (requests.has(event.request_id)) return false;
  requests.add(event.request_id);
  seen.set(event, requests);
  return true;
}

// An interruption may leave the call in "listening" without a status change.
export const handoffPlayback = new EventTarget();

export async function readChiefOwner(sessionId?: string | null, threadId?: string | null): Promise<LiveTalkerStatus | null> {
  const status = await api.voiceLiveStatus(AbortSignal.timeout(5000)).catch(() => null);
  return sessionId && threadId && status?.active && status.session_id === sessionId &&
    status.thread_id === threadId && status.provider === "local_hybrid" ? status : null;
}
