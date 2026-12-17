// G11 Phase 2: the dedicated Explain row for the authenticated `delegated_work` context source.
// Only recorded metadata is shown; the W5 note already carries at/state/reason and the 8 counts.
import type { JsonValue } from "../../../../api/types";
import { asNumber, asRecord, asText, type EvidenceLevel, type EvidenceTone } from "./evidenceFormat";

export const DELEGATED_WORK_SOURCE_NAME = "Delegated work status";
export const DELEGATED_WORK_SOURCE_ORIGIN = "Crew board";

const COUNT_KEYS = ["running_workers", "waiting_workers", "open_tasks", "awaiting_verification", "blocked_tasks", "ready_tasks", "running_jobs", "queued_direct_messages"] as const;

/** The common row fields the caller already built; no import back into contextEvidence (no arch cycle). */
type DelegatedRowBase = {
  evidence: EvidenceLevel;
  evidenceLabel: string;
  tone: EvidenceTone;
  digest: string | null;
  unchanged: boolean;
  bytes: number | null;
  count: number | null;
  required: string[];
  included: boolean | null;
  omitted: boolean;
  note: string | null;
};

function fallbackDetail(body: Record<string, JsonValue>): string {
  const state = asText(body.state) ?? "unknown";
  const reason = asText(body.reason);
  const at = asText(body.at) ?? "time unknown";
  const counts = COUNT_KEYS.map((key) => asNumber(body[key]) ?? 0);
  return (
    "Recorded " + at + ": state " + state + (reason ? " (" + reason + ")" : "") +
    "; running workers " + counts[0] + ", waiting workers " + counts[1] + ", open tasks " + counts[2] +
    ", awaiting verification " + counts[3] + ", blocked tasks " + counts[4] + ", ready tasks " + counts[5] +
    ", running jobs " + counts[6] + ", queued messages " + counts[7] +
    ". Counts may change while work runs; does not prove the model used it. Data only; starts no work." +
    (state === "unknown" ? " Counts may be incomplete." : "")
  );
}

/** One dedicated Explain row for the recorded delegated-work source; raw fallback is not used for this kind. */
export function delegatedWorkRow(base: DelegatedRowBase, declared: string | null, origin: string, record: unknown, index: number) {
  const body = (asRecord(record as JsonValue | undefined) ?? {}) as Record<string, JsonValue>;
  const state = asText(body.state) ?? "unknown";
  const reason = asText(body.reason) ?? null;
  const counts = COUNT_KEYS.map((key) => asNumber(body[key]) ?? 0);
  const detail = base.note ?? fallbackDetail(body);
  return {
    ...base,
    kind: "delegated_work",
    key: "delegated_work:" + index,
    name: declared || DELEGATED_WORK_SOURCE_NAME,
    origin: origin || DELEGATED_WORK_SOURCE_ORIGIN,
    detail,
    delegatedState: state,
    delegatedReason: reason,
    delegatedCounts: JSON.stringify(Object.fromEntries(COUNT_KEYS.map((key, position) => [key, counts[position] ?? 0]))),
  };
}
