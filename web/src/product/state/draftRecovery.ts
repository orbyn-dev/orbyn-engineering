import { serviceUrl } from "../../api/origin";

export interface DraftRecovery {
  launch: { phase: "sending" | "uncertain"; threadId: string | null } | null;
  missingAttachments: boolean;
  recoveryUnavailable: boolean;
}

const empty: DraftRecovery = { launch: null, missingAttachments: false, recoveryUnavailable: false };
const key = (project: string) => "orbyn.draft-recovery.v1:" +
  JSON.stringify([new URL(serviceUrl("/"), window.location.href).origin, project]);

/** A reload loses in-memory files and the result of any pending request. Neither is replayed. */
export function readDraftRecovery(project: string | null): DraftRecovery {
  if (!project) return empty;
  try {
    const raw = sessionStorage.getItem(key(project));
    if (!raw) return empty;
    const value: unknown = JSON.parse(raw);
    if (!value || typeof value !== "object" || !("attachments" in value) || typeof value.attachments !== "boolean"
      || !("sent" in value) || typeof value.sent !== "boolean" || !("thread" in value)
      || (value.thread !== null && (typeof value.thread !== "string" || !/^[\w-]{1,128}$/.test(value.thread)))) {
      return { ...empty, recoveryUnavailable: true };
    }
    return {
      launch: value.sent ? { phase: "uncertain", threadId: value.thread } : null,
      missingAttachments: value.attachments, recoveryUnavailable: false,
    };
  } catch {
    return { ...empty, recoveryUnavailable: true };
  }
}

/** Only presence flags and the created thread ID. Never persist a File, text, source, preview or error. */
export function saveDraftRecovery(project: string | null, launch: DraftRecovery["launch"], attachments: boolean) {
  if (!project) return true;
  try {
    if (!launch && !attachments) sessionStorage.removeItem(key(project));
    else sessionStorage.setItem(key(project), JSON.stringify({ sent: !!launch, thread: launch?.threadId ?? null, attachments }));
    return true;
  } catch {
    return false;
  }
}
