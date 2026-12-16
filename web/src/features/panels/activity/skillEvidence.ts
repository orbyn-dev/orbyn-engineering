import type { WireThreadEvent } from "../../../api/types";
import type { SkillSelectionBasis } from "../../../generated/SkillSelectionBasis";
import type { useWorkspace } from "../../../product/state/workspace";

export interface SkillEvidence {
  id: string;
  source: "Library" | "Device";
  digest: string;
  revision: string | null;
  /** Referenced file in the skill folder; absent on a legacy receipt (SKILL.md). */
  file?: string;
  /** True when the MCP response was capped and the receipt is partial, never full delivery. */
  partial?: boolean;
  originalDigest?: string;
  originalBytes?: number;
  deliveredBytes?: number;
  /** Why the skill was selected for this load (absent on legacy receipts). */
  selectionBasis?: SkillSelectionBasis;
  /** Bounded, redacted purpose from the tool call; never derived from the prompt or body. */
  purpose?: string;
}

const SHA256 = /^[a-f0-9]{64}$/i;
const UNSAFE = /[\\:\p{Cc}\p{Cf}]|\[(?:redacted|masked|hidden)\]|•{4}/iu;
/** Keys an extended receipt produced by tools/skills.rs may carry. Unknown keys are rejected. */
const RECEIPT_KEYS = new Set([
  "skill_id", "source", "digest", "library_revision", "file", "original_digest",
  "original_bytes", "delivered_bytes", "truncated", "pinned", "body_digest",
  "selection_basis", "purpose",
]);

const SELECTION_BASES: readonly SkillSelectionBasis[] = [
  "explicit_profile", "default_allowed", "device_approved", "optional_discovery",
];
const PURPOSE_CONTROL = /[\p{Cc}\p{Cf}]/u;
const RECEIPT_EVENTS = new Set(["skill.loaded", "skill.partial"]);

function validFile(value: unknown): value is string {
  if (typeof value !== "string" || !value || value.length > 512) return false;
  if (UNSAFE.test(value) || value.startsWith("/") || value.endsWith("/")) return false;
  const parts = value.split("/");
  return parts.length > 0 && parts.every((part) => part !== "" && part !== "." && part !== "..");
}

function sha(value: unknown): value is string {
  return typeof value === "string" && SHA256.test(value);
}

function bytes(value: unknown): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
}

/** Only the service's explicit load receipt establishes provenance. Never display file bodies or local paths. */
export function skillEvidence(value: unknown, eventName: string = "skill.loaded"): SkillEvidence | null {
  if (!value || typeof value !== "object" || Array.isArray(value)) return null;
  if (!Object.keys(value).every((key) => RECEIPT_KEYS.has(key))) return null;
  const record = value as Record<string, unknown>;
  const { skill_id: id, source, digest, library_revision: revision } = record;
  // Library folders may contain spaces or Unicode. Device-local skills use
  // the lowercase slug grammar in tools/local_skills.rs.
  if (typeof id !== "string" || !id.trim() || id === "." || id === ".." ||
    /[\\/:\p{Cc}\p{Cf}]|\[(?:redacted|masked|hidden)\]|•{4}/iu.test(id) ||
    (source !== "library" && source !== "device") || !sha(digest)) return null;
  if (source === "device" && (id.length > 64 || !/^[a-z0-9]+(?:-[a-z0-9]+)*$/.test(id) ||
    /^(?:con|prn|aux|nul|com[1-9]|lpt[1-9])$/.test(id))) return null;
  if (revision !== null && (source !== "library" || typeof revision !== "string" || !/^(?:[a-f0-9]{40}|[a-f0-9]{64})$/i.test(revision))) return null;

  // Extended evidence (file, original/delivered digests and bytes, truncation, pinned).
  // A legacy receipt has none of these keys and remains valid.
  let file: string | undefined;
  if ("file" in record) {
    if (!validFile(record.file)) return null;
    file = record.file;
  }
  let originalDigest: string | undefined;
  if ("original_digest" in record) {
    if (!sha(record.original_digest)) return null;
    originalDigest = record.original_digest;
  }
  if ("body_digest" in record && !sha(record.body_digest)) return null;
  let originalBytes: number | undefined;
  if ("original_bytes" in record) {
    if (!bytes(record.original_bytes)) return null;
    originalBytes = record.original_bytes;
  }
  let deliveredBytes: number | undefined;
  if ("delivered_bytes" in record) {
    if (!bytes(record.delivered_bytes)) return null;
    deliveredBytes = record.delivered_bytes;
  }
  let truncated: boolean | undefined;
  if ("truncated" in record) {
    if (typeof record.truncated !== "boolean") return null;
    truncated = record.truncated;
  }
  if ("pinned" in record && typeof record.pinned !== "boolean") return null;
  let selectionBasis: SkillSelectionBasis | undefined;
  if ("selection_basis" in record) {
    if (typeof record.selection_basis !== "string" ||
      !(SELECTION_BASES as readonly string[]).includes(record.selection_basis)) return null;
    selectionBasis = record.selection_basis as SkillSelectionBasis;
  }
  let purpose: string | undefined;
  if ("purpose" in record) {
    if (typeof record.purpose !== "string" || !record.purpose ||
      Array.from(record.purpose).length > 160 || PURPOSE_CONTROL.test(record.purpose)) return null;
    purpose = record.purpose;
  }
  // Truncation must agree with the digests and byte counts it claims.
  if (truncated === false) {
    if (originalDigest !== undefined && originalDigest.toLowerCase() !== digest.toLowerCase()) return null;
    if (originalBytes !== undefined && deliveredBytes !== undefined && originalBytes !== deliveredBytes) return null;
  }
  if (truncated === true && originalDigest !== undefined && originalDigest.toLowerCase() === digest.toLowerCase()) return null;

  const evidence: SkillEvidence = {
    id, source: source === "library" ? "Library" : "Device", digest, revision,
  };
  if (file !== undefined) evidence.file = file;
  if (truncated !== undefined) evidence.partial = truncated;
  if (originalDigest !== undefined) evidence.originalDigest = originalDigest;
  if (originalBytes !== undefined) evidence.originalBytes = originalBytes;
  if (deliveredBytes !== undefined) evidence.deliveredBytes = deliveredBytes;
  // A `skill.partial` event is a partial read even when it names a supporting file
  // (truncated false) or a capped root; only a complete root `skill.loaded` is full.
  if (eventName === "skill.partial") evidence.partial = true;
  if (selectionBasis !== undefined) evidence.selectionBasis = selectionBasis;
  if (purpose !== undefined) evidence.purpose = purpose;
  return evidence;
}

interface SkillReceipt {
  skill: SkillEvidence;
  seq: number;
  ts: string;
}

/** Pass the visible events after applying rewinds. Preserve individual loads in
 * Activity, but reject ambiguous starts, foreign runs and malformed receipts. */
export function skillReceipts(events: readonly WireThreadEvent[], threadId: string): Map<string, SkillReceipt[]> {
  const result = new Map<string, SkillReceipt[]>();
  if (!events.some(({ event }) => event.type === "CUSTOM" && RECEIPT_EVENTS.has(event.name))) return result;
  const started = new Set<string>();
  let active: string | null = null;
  let last = 0;
  for (const { thread_id, run_id, event, seq, ts } of events) {
    if (thread_id !== threadId) continue;
    if (!Number.isSafeInteger(seq) || seq <= last) return new Map();
    last = seq;
    if (event.type === "RUN_STARTED") {
      active = run_id?.trim() && event.runId === run_id && event.threadId === threadId && !started.has(run_id)
        ? run_id : null;
      if (run_id) {
        if (!active) result.delete(run_id);
        started.add(run_id);
      }
      continue;
    }
    if (!active || active !== run_id) continue;
    if (event.type === "RUN_FINISHED" || event.type === "RUN_ERROR") {
      if (event.type === "RUN_FINISHED" && (event.threadId !== threadId || event.runId !== active)) result.delete(active);
      active = null;
      continue;
    }
    if (event.type !== "CUSTOM" || !RECEIPT_EVENTS.has(event.name)) continue;
    const skill = skillEvidence(event.value, event.name);
    if (!skill) continue;
    const skills = result.get(active) ?? [];
    skills.push({ skill, seq, ts });
    result.set(active, skills);
  }
  return result;
}

export function trustedReceiptThread(state: ReturnType<typeof useWorkspace.getState>, id: string) {
  const thread = state.threads[id];
  return !!thread && thread.id === id && !thread.scratch && !thread.source && !thread.imported_at &&
    !thread.project_removed && !thread.lifecycle?.parent_thread_id && !state.projects.error &&
    !state.missingThreads[id] && !state.threadIds[thread.project_id]?.error &&
    !!state.projects.data?.some((project) => project.id === thread.project_id && project.trusted &&
      !project.scratch && !project.library && project.path !== state.managed.data?.library?.path);
}
