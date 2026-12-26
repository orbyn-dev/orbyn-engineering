import { api } from "../../../api/client";
import type { LiveTalkerStreamEvent } from "../../../api/types";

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

export async function stopChiefSession(id: string): Promise<boolean> {
  const result = await api.voiceLiveStopSession(id).catch(() => null);
  // A mismatch is an acknowledged no-op. Never fall back to a global stop.
  return result?.stopped === false || (result?.stopped === true && result.session_id === id);
}

export function recoverChief(
  sessionId: string | null, threadId: string | null, attempt: number, signal: AbortSignal,
  current: () => boolean, detach: () => void, stop: () => void, resume: (muted: boolean) => void,
) {
  const timer = setTimeout(async () => {
    if (!current()) return;
    const status = await api.voiceLiveStatus(AbortSignal.timeout(5000)).catch(() => null);
    if (!current()) return;
    if (status && (!status.active || (status.session_id && status.session_id !== sessionId))) return detach();
    if (attempt >= 2 || !sessionId || !threadId || !status || status.error || status.session_id !== sessionId ||
        status.thread_id !== threadId || status.provider !== "local_hybrid") return stop();
    resume(Boolean(status.muted));
  }, 350 * 2 ** attempt);
  signal.addEventListener("abort", () => clearTimeout(timer), { once: true });
}

export function unconfirmedStop(sessionId: string) {
  return { active: true, chiefChat: true, resumeChief: false, threadId: null, sessionId, status: "error" as const,
    error: "The microphone may still be live. Reconnect or update the service, then choose End call again." };
}

// Both Start commands replace the current owner. An old request can execute
// after hangup, so a redial must wait through its completion and cleanup.
// Bound the UI wait without granting ownership to an overlapping operation.
export async function waitForPreviousCall(pending: () => Promise<void> | null): Promise<boolean> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timeout = new Promise<false>((resolve) => { timer = setTimeout(() => resolve(false), 15_000); });
  try {
    while (pending()) {
      if (await Promise.race([pending(), timeout]) === false) return false;
    }
    return true;
  } finally { clearTimeout(timer); }
}
