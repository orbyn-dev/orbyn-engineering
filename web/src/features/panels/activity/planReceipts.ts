import type { WireThreadEvent } from "../../../api/types";
import type { ActivityRow } from "./activityRow";

interface Stamp {
  id: string;
  revision: number;
  attempt: 1 | 2;
  masked: boolean;
}

function stamp(value: unknown): Stamp | null {
  if (!value || typeof value !== "object" || Array.isArray(value)) return null;
  const { plan_id: id, revision, attempt, constraints_masked: masked } = value as Record<string, unknown>;
  if (typeof id !== "string" || !id.trim() || typeof revision !== "number" || !Number.isSafeInteger(revision) ||
      revision < 1 || revision > 0xffffffff || (attempt !== 1 && attempt !== 2) || typeof masked !== "boolean") return null;
  return { id, revision, attempt, masked };
}

/** A partial log can start at inclusion. Preparation alone never proves startup.
 * Only reconcile stamps from the same service run and attempt. Keep opaque plan IDs out of Activity. */
export function planReceipts(events: readonly WireThreadEvent[], threadId: string): ActivityRow[] {
  type Pair = { stamp: Stamp; prepared?: WireThreadEvent; included?: WireThreadEvent };
  const groups = new Map<string, Pair | null>();
  for (const wire of events) {
    const { thread_id, run_id, seq, event } = wire;
    if (thread_id !== threadId || !run_id?.trim() || !Number.isSafeInteger(seq) || seq < 1 || event.type !== "CUSTOM" ||
      (event.name !== "session_plan.prepared" && event.name !== "session_plan.included")) continue;
    const current = stamp(event.value);
    if (!current) continue;
    const key = JSON.stringify([run_id, current.attempt]);
    const prior = groups.get(key);
    if (prior === null) continue;
    const kind = event.name === "session_plan.included" ? "included" : "prepared";
    if (prior && (prior[kind] || prior.stamp.id !== current.id || prior.stamp.revision !== current.revision ||
        prior.stamp.masked !== current.masked)) {
      groups.set(key, null);
      continue;
    }
    groups.set(key, { ...prior, stamp: current, [kind]: wire });
  }
  const rows: ActivityRow[] = [];
  for (const pair of groups.values()) {
    if (!pair) continue;
    const { prepared, included, stamp } = pair;
    const event = included ?? prepared;
    if (!event || (prepared && included && prepared.seq >= included.seq)) continue;
    const status = !prepared ? "Incomplete receipt" : included ? "Included" : "Prepared";
    const label = `Plan revision ${stamp.revision} · ${status}`;
    const masking = stamp.masked ? "Constraints masked" : "No constraints masked";
    const detail = `Attempt ${stamp.attempt} · ${status === "Included" ? masking : "Inclusion unconfirmed"}`;
    rows.push({
      entry: { seq: event.seq, ts: event.ts, label, detail, tone: "neutral" }, label,
      runId: event.run_id, failed: false, action: null, receipt: { status, masking },
    });
  }
  return rows;
}
