import type { JsonValue, WireThreadEvent } from "../../../../api/types";
import {
  asNumber,
  asRecord,
  asStringList,
  asText,
  digestLabel,
  EVIDENCE_LEVEL_LABEL,
  EVIDENCE_LEVEL_TONE,
  levelOf,
  omissionReason,
  safeRelativePath,
  safeText,
  type EvidenceLevel,
  type EvidenceTone,
} from "./evidenceFormat";

// ---------------------------------------------------------------- context inclusion

export interface ContextSourceRow {
  key: string;
  name: string;
  origin: string;
  digest: string | null;
  detail: string;
  evidence: EvidenceLevel;
  evidenceLabel: string;
  tone: EvidenceTone;
  unchanged: boolean;
}

export interface ContextEvidence {
  /** True when a service-attested context.injection record exists in the loaded events. */
  hasInjection: boolean;
  attempt: string | null;
  task: string | null;
  checkpoint: string | null;
  rows: ContextSourceRow[];
  /** True when the instruction scan was incomplete; prior inventory is kept for comparison only. */
  instructionsComplete: boolean;
  instructionChanges: { added: string[]; changed: string[]; removed: string[]; omitted: string[] };
  afterCompaction: boolean;
  restoreNote: string | null;
  restoreRequired: string[];
  restoredInstructionPaths: string[];
  toolCallsReplayed: number | null;
  skillBodiesRedelivered: number | null;
  /** False on bare run kinds such as /compact: the context was assembled but not sent. */
  contextSent: boolean;
  /** Reserved provider confirmation; the service reports unknown on this path. */
  providerConfirmed: EvidenceLevel;
  sourceCount: number;
}

const EMPTY_CONTEXT: ContextEvidence = {
  hasInjection: false,
  attempt: null,
  task: null,
  checkpoint: null,
  rows: [],
  instructionsComplete: true,
  instructionChanges: { added: [], changed: [], removed: [], omitted: [] },
  afterCompaction: false,
  restoreNote: null,
  restoreRequired: [],
  restoredInstructionPaths: [],
  toolCallsReplayed: null,
  skillBodiesRedelivered: null,
  contextSent: true,
  providerConfirmed: "unknown",
  sourceCount: 0,
};

/** One context source row; malformed records (unsafe paths, unknown kinds) are dropped or labelled Unknown. */
function sourceRow(source: JsonValue, index: number): ContextSourceRow | null {
  const body = asRecord(source);
  if (!body) return null;
  const kind = asText(body.kind) ?? "";
  const declared = safeText(asText(body.name));
  const origin = safeText(asText(body.origin)) ?? "";
  const evidence = levelOf(body.evidence);
  const digest = digestLabel(asText(body.version));
  const unchanged = body.unchanged === true;
  const base = { evidence, evidenceLabel: EVIDENCE_LEVEL_LABEL[evidence], tone: EVIDENCE_LEVEL_TONE[evidence], digest, unchanged };
  const rawPath = asText(body.path);
  const instruction = kind === "instruction" || kind === "instructions" || (kind === "" && rawPath !== null);
  if (instruction) {
    // Security: only a relative, bounded, control-free path is shown; anything else is dropped.
    const path = safeRelativePath(rawPath ?? declared);
    if (!path) return null;
    const scope = safeText(asText(body.scope), 120);
    const state = asText(body.state);
    const reason = omissionReason(asText(body.reason));
    const omitted = state === "omitted";
    const originName = origin && origin !== "checkout" ? origin : null;
    return {
      ...base,
      key: "instruction:" + path + ":" + index,
      name: path,
      origin: "Workspace instructions" + (originName ? " · " + originName : "") + (scope ? " · " + scope : ""),
      detail: omitted
        ? "Omitted from this attempt" + (reason ? " (" + reason + ")" : "") + ". An omitted instruction is never shown as delivered."
        : evidence === "included_by_orbyn"
          ? "Included by Orbyn at assembly; no provider receipt. Delivery does not prove the instruction was followed."
          : "Resolved from the trusted checkout. Available does not mean the worker read it; a file read does not prove inclusion.",
    };
  }
  if (kind === "context") {
    const included = body.included !== false && evidence !== "selected";
    return {
      ...base,
      key: "context:" + index,
      name: "Orbyn context",
      origin: "Orbyn run context",
      detail: included
        ? "Assembled into the request by Orbyn; no provider receipt. Delivery does not prove the instruction was followed."
        : "Run context not sent (bare run kind). It was assembled but not sent.",
    };
  }
  if (kind === "brief") {
    return {
      ...base,
      key: "brief:" + index,
      name: "Attempt brief",
      origin: origin === "crew" ? "Crew brief" : origin === "person" ? "Person prompt" : "Brief",
      detail: "Included by Orbyn at dispatch. A changed brief creates a new attempt.",
    };
  }
  if (kind === "skills") {
    const count = asNumber(body.count);
    const required = asStringList(body.required).map((entry) => safeText(entry, 80)).filter((entry): entry is string => entry !== null);
    const inventoryComplete = body.inventory_complete !== false;
    return {
      ...base,
      key: "skills:" + index,
      name: "Selected skills" + (count !== null ? " · " + count : ""),
      origin: "Skill inventory",
      detail: "Selected by Orbyn" + (required.length > 0 ? " · required: " + required.slice(0, 5).join(", ") + (required.length > 5 ? " +" + (required.length - 5) : "") : "") + (inventoryComplete ? "" : " · inventory incomplete; a prior inventory is kept for comparison only") + ". A catalog entry shows availability; loading is a separate operation and use is never claimed.",
    };
  }
  if (kind === "provider") {
    return {
      ...base,
      key: "provider:" + index,
      name: "Provider context",
      origin: origin || "provider",
      evidence: "unknown",
      evidenceLabel: EVIDENCE_LEVEL_LABEL.unknown,
      tone: "muted",
      detail: "Context unavailable · provider did not report context. The provider owns its prompt and reports no delivery receipt; Orbyn makes no claim about what it included.",
    };
  }
  return {
    ...base,
    key: "source:" + (safeText(kind, 40) ?? "unknown") + ":" + index,
    name: declared || safeText(kind, 40) || "Context source",
    origin: origin || "unknown origin",
    detail: "Evidence level " + EVIDENCE_LEVEL_LABEL[evidence] + "; no claim is made beyond the recorded evidence.",
  };
}

/**
 * Builds the per-worker context inclusion reading from the latest valid context.injection event
 * (schema 1, matching worker when given). Malformed events are ignored rather than guessed.
 */
export function contextEvidenceOf(events: readonly WireThreadEvent[], workerThreadId?: string | null): ContextEvidence {
  let latest: WireThreadEvent | null = null;
  for (const wire of events) {
    if (wire.event.type !== "CUSTOM" || wire.event.name !== "context.injection") continue;
    const body = asRecord(wire.event.value);
    if (!body || body.schema !== 1) continue;
    const worker = asText(body.worker);
    if (workerThreadId && worker && worker !== workerThreadId) continue;
    latest = wire;
  }
  if (!latest || latest.event.type !== "CUSTOM") return EMPTY_CONTEXT;
  const body = asRecord(latest.event.value);
  if (!body) return EMPTY_CONTEXT;
  const rawSources = Array.isArray(body.sources) ? body.sources : [];
  const rows = rawSources.map((source, index) => sourceRow(source, index)).filter((row): row is ContextSourceRow => row !== null);
  const instructions = asRecord(body.instructions);
  const reportedComplete = instructions?.complete;
  const changes = {
    added: instructions ? asStringList(instructions.added) : [],
    changed: instructions ? asStringList(instructions.changed) : [],
    removed: instructions ? asStringList(instructions.removed) : [],
    omitted: instructions ? asStringList(instructions.omitted) : [],
  };
  const restore = asRecord(body.restore);
  const restoreCount = (key: string): number | null => {
    const value = restore?.[key];
    return typeof value === "number" && Number.isFinite(value) ? value : null;
  };
  const checkpointValue = body.checkpoint;
  return {
    hasInjection: true,
    attempt: safeText(asText(body.attempt), 120),
    task: safeText(asText(body.task), 120),
    checkpoint: safeText(typeof checkpointValue === "string" ? checkpointValue : null, 300),
    rows,
    instructionsComplete: reportedComplete !== false,
    instructionChanges: changes,
    afterCompaction: body.after_compaction === true,
    restoreNote: restore ? safeText(asText(restore.note), 400) : null,
    restoreRequired: restore ? asStringList(restore.required_restored).map((entry) => safeText(entry, 60)).filter((entry): entry is string => entry !== null) : [],
    restoredInstructionPaths: restore
      ? asStringList(restore.instruction_paths).map(safeRelativePath).filter((entry): entry is string => entry !== null)
      : [],
    toolCallsReplayed: restoreCount("tool_calls_replayed"),
    skillBodiesRedelivered: restoreCount("skill_bodies_redelivered"),
    contextSent: body.context_sent !== false,
    providerConfirmed: levelOf(body.provider_confirmation),
    sourceCount: rows.length,
  };
}
