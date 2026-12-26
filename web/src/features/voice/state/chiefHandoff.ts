import type { LiveVoiceCallState } from "./liveVoiceCallStore";

type Receipt = NonNullable<LiveVoiceCallState["handoff"]>;
const seen = new WeakMap<Receipt, Set<string>>();

export function acceptsHandoff(s: LiveVoiceCallState, event: Receipt): boolean {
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
