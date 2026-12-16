import type { WireThreadEvent } from "../../../../api/types";
import { skillReceipts } from "../../../panels";
import type { SkillSelectionBasis } from "../../../../generated/SkillSelectionBasis";
import { shortClock } from "../session/sessionFormat";
import { asRecord, asText, safeRelativePath, safeText } from "./evidenceFormat";

export interface SkillReceiptRow {
  key: string;
  skillId: string;
  source: string;
  file: string | null;
  digest: string | null;
  revision: string | null;
  /** True when the delivered body was capped: a partial read, never a full delivery. */
  partial: boolean;
  originalDigest: string | null;
  originalBytes: number | null;
  deliveredBytes: number | null;
  /** Why the load was selected; absent on legacy receipts. */
  selectionBasis: SkillSelectionBasis | null;
  /** Bounded redacted purpose from the tool call; never prompt/body text. */
  purpose: string | null;
  at: string | null;
  /** How many times this exact receipt appeared in the loaded events. */
  count: number;
}

export interface SkillUnavailableRow {
  key: string;
  skillId: string;
  source: string | null;
  file: string | null;
  reason: string;
  reasonLabel: string;
  pinned: boolean;
  at: string | null;
}

export interface SkillEvidenceModel {
  receipts: SkillReceiptRow[];
  unavailable: SkillUnavailableRow[];
}

const UNAVAILABLE_REASON_LABEL: Record<string, string> = {
  not_allowed: "not allowed for this attempt",
  not_in_inventory: "not part of this attempt's pinned inventory",
  revoked: "revoked",
  source_changed: "the source changed",
  revision_changed: "the content changed",
  missing: "missing",
  unreadable: "unreadable",
  not_part_of_pinned_revision: "not part of the pinned revision",
  inventory_unavailable: "inventory unavailable",
  too_large: "too large",
};

function shortDigest(value: string | null): string | null {
  if (!value) return null;
  return value.length <= 12 ? "sha256:" + value : "sha256:" + value.slice(0, 8) + "…" + value.slice(-4);
}

/**
 * Skill receipts and unavailable-skill events from the loaded worker transcript. A receipt proves
 * delivery, never that the model used the skill; a capped delivery is a partial read; an
 * unavailable pinned skill is never replaced by a same-named one.
 */
export function skillEvidenceOf(events: readonly WireThreadEvent[], threadId: string): SkillEvidenceModel {
  if (!threadId) return { receipts: [], unavailable: [] };
  const receiptsByKey = new Map<string, SkillReceiptRow>();
  for (const list of skillReceipts(events, threadId).values()) {
    for (const receipt of list) {
      const skill = receipt.skill;
      const source = skill.source === "Library" ? "Library" : "Device";
      const file = skill.file ?? null;
      const partial = skill.partial === true;
      // A repeated load collapses only when its served bytes and selection reason agree;
      // two loads of the same skill with different bases/purposes stay separate choices.
      const key = [
        source, skill.id, file ?? "SKILL.md", skill.digest, partial ? "partial" : "full",
        skill.selectionBasis ?? "", skill.purpose ?? "",
      ].join("|");
      const existing = receiptsByKey.get(key);
      if (existing) {
        existing.count += 1;
        continue;
      }
      receiptsByKey.set(key, {
        key,
        skillId: skill.id,
        source,
        file,
        digest: shortDigest(skill.digest),
        revision: skill.revision,
        partial,
        originalDigest: shortDigest(skill.originalDigest ?? null),
        originalBytes: skill.originalBytes ?? null,
        deliveredBytes: skill.deliveredBytes ?? null,
        selectionBasis: skill.selectionBasis ?? null,
        purpose: skill.purpose ?? null,
        at: shortClock(receipt.ts),
        count: 1,
      });
    }
  }
  const unavailableByKey = new Map<string, SkillUnavailableRow>();
  for (const wire of events) {
    if (wire.thread_id !== threadId) continue;
    if (wire.event.type !== "CUSTOM" || wire.event.name !== "skill.unavailable") continue;
    const body = asRecord(wire.event.value);
    if (!body) continue;
    const skillId = safeText(asText(body.skill_id), 100);
    if (!skillId) continue;
    const rawReason = asText(body.reason);
    const reason = rawReason && UNAVAILABLE_REASON_LABEL[rawReason] ? rawReason : "unknown";
    const reasonLabel = UNAVAILABLE_REASON_LABEL[reason] ?? "reason not reported";
    const file = safeRelativePath(asText(body.file) ?? null);
    const sourceRaw = asText(body.source);
    const source = sourceRaw === "library" ? "Library" : sourceRaw === "device" ? "Device" : null;
    const key = [skillId, file ?? "", reason].join("|");
    if (unavailableByKey.has(key)) continue;
    unavailableByKey.set(key, {
      key,
      skillId,
      source,
      file,
      reason,
      reasonLabel,
      pinned: body.pinned === true,
      at: shortClock(wire.ts),
    });
  }
  return { receipts: [...receiptsByKey.values()], unavailable: [...unavailableByKey.values()] };
}
