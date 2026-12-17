import type { JsonValue, WireThreadEvent } from "../../../../api/types";
import type { SessionContext } from "../../../../generated/SessionContext";
import type { SessionContextSource } from "../../../../generated/SessionContextSource";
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
import { selectedSkillsOf, type SelectedSkillRow } from "./planE/contextSelection";
import { delegatedWorkRow } from "./delegatedWorkEvidence";
export type { SelectedSkillRow };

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
  /** Recorded source kind (instruction, context, brief, skills, provider or an unknown value). */
  kind: string;
  bytes: number | null;
  count: number | null;
  required: string[];
  included: boolean | null;
  /** True when this instruction appears in the record's omitted list. */
  omitted: boolean;
  note: string | null;
  /** G11 Phase 2: recorded delegated-work state, reason and counts for the dedicated row. */
  delegatedState?: string;
  delegatedReason?: string | null;
  delegatedCounts?: string;
  /** K3-a: per-choice selection basis for a skills source (metadata only; no purpose here). */
  selected?: SelectedSkillRow[];
  selectedOmitted?: number;
}

export interface ContextEvidence {
  /** True when a service-attested context record exists (session view or raw context.injection event). */
  hasInjection: boolean;
  attempt: string | null;
  task: string | null;
  checkpoint: string | null;
  rows: ContextSourceRow[];
  /** True when the instruction scan was complete; a partial scan keeps the prior inventory for comparison only. */
  instructionsComplete: boolean;
  /** As recorded: complete, partial, unavailable, or an unreported value. */
  instructionsState: string | null;
  instructionChanges: { added: string[]; changed: string[]; removed: string[]; omitted: string[] };
  afterCompaction: boolean;
  restoreNote: string | null;
  restoreRequired: string[];
  restoredInstructionPaths: string[];
  toolCallsReplayed: number | null;
  skillBodiesRedelivered: number | null;
  /** False on bare run kinds such as /compact: the context was assembled but not sent. */
  contextSent: boolean;
  /** Confirmation level; the service reports unknown on this path. */
  providerConfirmed: EvidenceLevel;
  sourceCount: number;
  /** The assembly time, when the record carries one. */
  at: string | null;
  engine: string | null;
  schema: number | null;
  /** Instruction paths the record lists as omitted, from either source. */
  omitted: string[];
  /** Where the reading came from: the session view's service-attested record or raw loaded events. */
  source: "session" | "events" | "none";
  /** True when raw same-attempt events added omission reasons/restore facts to the session record. */
  enriched: boolean;
}

const EMPTY_CONTEXT: ContextEvidence = {
  hasInjection: false,
  attempt: null,
  task: null,
  checkpoint: null,
  rows: [],
  instructionsComplete: true,
  instructionsState: null,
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
  at: null,
  engine: null,
  schema: null,
  omitted: [],
  source: "none",
  enriched: false,
};

function safeList(values: readonly (string | null | undefined)[], max: number, limit = 50): string[] {
  const out: string[] = [];
  for (const value of values) {
    const text = safeText(value ?? null, max);
    if (text && !out.includes(text)) out.push(text);
    if (out.length >= limit) break;
  }
  return out;
}

function safePaths(values: readonly (string | null | undefined)[], limit = 50): string[] {
  const out: string[] = [];
  for (const value of values) {
    const path = safeRelativePath(value ?? null);
    if (path && !out.includes(path)) out.push(path);
    if (out.length >= limit) break;
  }
  return out;
}

function countOf(value: number | bigint | null | undefined): number | null {
  if (typeof value === "number" && Number.isFinite(value) && value >= 0) return value;
  if (typeof value === "bigint" && value >= 0n && value <= BigInt(Number.MAX_SAFE_INTEGER)) return Number(value);
  return null;
}

function basename(path: string): string {
  return path.split("/").pop() ?? path;
}

const HONEST_DELIVERY = "Recorded delivery does not prove the model used or followed it.";

/** One context source row from a raw event; malformed records (unsafe paths, unknown kinds) are dropped or labelled Unknown. */
function rawSourceRow(source: JsonValue, index: number): ContextSourceRow | null {
  const body = asRecord(source);
  if (!body) return null;
  const kind = asText(body.kind) ?? "";
  const declared = safeText(asText(body.name));
  const origin = safeText(asText(body.origin)) ?? "";
  const evidence = levelOf(body.evidence);
  const digest = digestLabel(asText(body.version));
  const unchanged = body.unchanged === true;
  const bytes = asNumber(body.bytes);
  const count = asNumber(body.count);
  const included = body.included === true ? true : body.included === false ? false : null;
  const required = asStringList(body.required).map((entry) => safeText(entry, 80)).filter((entry): entry is string => entry !== null);
  const note = safeText(asText(body.note), 400);
  const base = {
    evidence, evidenceLabel: EVIDENCE_LEVEL_LABEL[evidence], tone: EVIDENCE_LEVEL_TONE[evidence], digest, unchanged,
    bytes, count, required, included, omitted: false, note,
  };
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
      kind: "instruction",
      key: "instruction:" + path + ":" + index,
      name: path,
      origin: "Workspace instructions" + (originName ? " · " + originName : "") + (scope ? " · " + scope : ""),
      omitted,
      detail: omitted
        ? "Omitted from this attempt" + (reason ? " (" + reason + ")" : "") + ". An omitted instruction is never shown as delivered."
        : evidence === "included_by_orbyn"
          ? "Included by Orbyn at assembly; no provider receipt. Delivery does not prove the instruction was followed."
          : "Resolved from the trusted checkout. Available does not mean the worker read it; a file read does not prove inclusion.",
    };
  }
  if (kind === "context") {
    const isIncluded = body.included !== false && evidence !== "selected";
    return {
      ...base,
      kind: "context",
      key: "context:" + index,
      name: "Orbyn context",
      origin: "Orbyn run context",
      included,
      detail: isIncluded
        ? "Assembled into the request by Orbyn; no provider receipt. " + HONEST_DELIVERY
        : "Run context not sent (bare run kind). It was assembled but not sent.",
    };
  }
  if (kind === "brief") {
    return {
      ...base,
      kind: "brief",
      key: "brief:" + index,
      name: "Attempt brief",
      origin: origin === "crew" ? "Crew brief" : origin === "person" ? "Person prompt" : "Brief",
      detail: "Included by Orbyn at dispatch. " + HONEST_DELIVERY,
    };
  }
  if (kind === "skills") {
    const inventoryComplete = body.inventory_complete !== false;
    const { selected, omitted: selectedOmitted } = selectedSkillsOf(body);
    return {
      ...base,
      kind: "skills",
      key: "skills:" + index,
      name: "Selected skills" + (count !== null ? " · " + count : ""),
      origin: "Skill inventory",
      detail: "Selected by Orbyn" + (required.length > 0 ? " · required: " + required.slice(0, 5).join(", ") + (required.length > 5 ? " +" + (required.length - 5) : "") : "") + (inventoryComplete ? "" : " · inventory incomplete; a prior inventory is kept for comparison only") + ". A catalog entry shows availability; loading is a separate operation and use is never claimed.",
      ...(selected.length > 0 ? { selected } : {}),
      ...(selectedOmitted > 0 ? { selectedOmitted } : {}),
    };
  }
  if (kind === "monitoring") {
    // W5's Chief monitoring block source: delivery as data, never proof the model used it.
    const label = declared && declared !== "chief_monitoring_notices" ? declared : "Chief monitoring notices";
    return {
      ...base,
      kind: "monitoring",
      key: "monitoring:" + index,
      name: label,
      origin: !origin || origin === "orbyn" ? "Orbyn monitoring" : origin,
      detail: note ?? "Delivered to the Chief's run context as data. Nothing was cancelled, stopped, restarted or retried; recorded delivery does not prove the model used or acted on it.",
    };
  }
  if (kind === "restored_plan") {
    // W5 F5 restored-plan source: only the worker's own pre-compaction plan, recorded data, once.
    return {
      ...base,
      kind: "restored_plan",
      key: "restored_plan:" + index,
      name: "Worker plan (restored once)" + (count !== null ? " · " + count + " item" + (count === 1 ? "" : "s") : ""),
      origin: origin === "orbyn" || !origin ? "Orbyn plan restore" : origin,
      detail: note ?? "Restored from the worker's own last recorded pre-compaction plan, once. Recorded data only: no plan is invented and the Chief's checklist is never substituted.",
    };
  }
  if (kind === "delegated_work") return delegatedWorkRow(base, declared, origin, body, index);
  if (kind === "provider") {
    return {
      ...base,
      kind: "provider",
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
    kind: kind || "unknown",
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
  const rows = rawSources.map((source, index) => rawSourceRow(source, index)).filter((row): row is ContextSourceRow => row !== null);
  const instructions = asRecord(body.instructions);
  const reportedComplete = instructions?.complete;
  const changes = {
    added: instructions ? asStringList(instructions.added) : [],
    changed: instructions ? asStringList(instructions.changed) : [],
    removed: instructions ? asStringList(instructions.removed) : [],
    omitted: instructions ? asStringList(instructions.omitted) : [],
  };
  const omitted = safePaths(changes.omitted);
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
    instructionsState: reportedComplete === false ? "partial" : "complete",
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
    at: latest.ts ?? null,
    engine: safeText(asText(body.engine), 60),
    schema: 1,
    omitted,
    source: "events",
    enriched: false,
  };
}

// ---------------------------------------------------------------- context sources from the session view

function sessionSourceRow(
  source: SessionContextSource,
  index: number,
  omitted: readonly string[],
  context: SessionContext,
): ContextSourceRow | null {
  const kind = safeText(source.kind ?? null, 40) ?? "unknown";
  const evidence = levelOf(source.evidence as JsonValue | undefined);
  const declared = safeText(source.name ?? null);
  const origin = safeText(source.origin ?? null) ?? "";
  const bytes = countOf(source.bytes);
  const count = countOf(source.count);
  const included = typeof source.included === "boolean" ? source.included : null;
  const required = safeList(source.required ?? [], 80);
  const note = safeText(source.note ?? null, 400);
  const base = {
    evidence, evidenceLabel: EVIDENCE_LEVEL_LABEL[evidence], tone: EVIDENCE_LEVEL_TONE[evidence],
    digest: digestLabel(source.version ?? null), unchanged: source.unchanged === true,
    kind, bytes, count, required, included, omitted: false, note,
  };
  if (kind === "instruction") {
    // The session record carries the file's display name only: never invent or reconstruct a path.
    const name = declared ? safeRelativePath(declared) : null;
    if (!name) return null;
    const originName = origin && origin !== "checkout" && origin !== "repo" ? origin : null;
    const omittedHere = omitted.includes(name) || omitted.some((path) => basename(path) === name)
      || (source.evidence === "unknown" && source.included === false);
    return {
      ...base,
      key: "instruction:" + name + ":" + index,
      name,
      origin: "Workspace instructions" + (originName ? " · " + originName : ""),
      omitted: omittedHere,
      detail: omittedHere
        ? "Omitted from this attempt. An omitted instruction is never shown as delivered; the exact path is listed under Omitted instructions, and absence is not deletion."
        : evidence === "included_by_orbyn"
          ? "Included by Orbyn at assembly; no provider receipt. " + HONEST_DELIVERY
          : evidence === "confirmed_by_provider"
            ? "The provider confirmed delivery; still no proof the model followed it."
            : "Resolved from the trusted checkout. Available does not mean included or read; a file read does not prove inclusion.",
    };
  }
  if (kind === "context") {
    const notSent = context.context_sent === false;
    return {
      ...base,
      key: "context:" + index,
      name: "Orbyn context",
      origin: "Orbyn run context",
      included,
      detail: notSent
        ? "Run context was assembled but not sent (bare run kind); it is not shown as included."
        : included === false || evidence === "selected"
          ? "Selected for the run but not confirmed as included. " + HONEST_DELIVERY
          : "Assembled into the request by Orbyn; no provider receipt. " + HONEST_DELIVERY + " The context body is not retained.",
    };
  }
  if (kind === "brief") {
    return {
      ...base,
      key: "brief:" + index,
      name: "Attempt brief",
      origin: origin === "crew" ? "Crew brief" : origin === "person" ? "Person prompt" : "Brief",
      included,
      detail: "Included by Orbyn at dispatch. " + HONEST_DELIVERY + " The brief body is not retained.",
    };
  }
  if (kind === "skills") {
    const { selected, omitted: selectedOmitted } = selectedSkillsOf(source as unknown as Record<string, unknown>);
    return {
      ...base,
      key: "skills:" + index,
      name: "Selected skills" + (count !== null ? " · " + count : ""),
      origin: "Skill inventory",
      detail: "Selected by Orbyn" + (required.length > 0 ? " · required: " + required.slice(0, 5).join(", ") + (required.length > 5 ? " +" + (required.length - 5) : "") : "") + ". A catalog entry shows availability; loading is a separate operation and use is never claimed.",
      ...(selected.length > 0 ? { selected } : {}),
      ...(selectedOmitted > 0 ? { selectedOmitted } : {}),
    };
  }
  if (kind === "monitoring") {
    // W5's Chief monitoring source in the session read model: delivery as data, never proof of use.
    const label = declared && declared !== "chief_monitoring_notices" ? declared : "Chief monitoring notices";
    return {
      ...base,
      kind: "monitoring",
      key: "monitoring:" + index,
      name: label,
      origin: !origin || origin === "orbyn" ? "Orbyn monitoring" : origin,
      detail: note ?? "Delivered to the Chief's run context as data. Nothing was cancelled, stopped, restarted or retried; recorded delivery does not prove the model used or acted on it.",
    };
  }
  if (kind === "restored_plan") {
    // W5 F5 restored-plan source in the session read model: the worker's own pre-compaction plan, once.
    const items = count;
    return {
      ...base,
      kind: "restored_plan",
      key: "restored_plan:" + index,
      name: "Worker plan (restored once)" + (items !== null ? " · " + items + " item" + (items === 1 ? "" : "s") : ""),
      origin: !origin || origin === "orbyn" ? "Orbyn plan restore" : origin,
      included,
      detail: note ?? "Restored from the worker's own last recorded pre-compaction plan, once. Recorded data only: no plan is invented and the Chief's checklist is never substituted.",
    };
  }
  if (kind === "delegated_work") return delegatedWorkRow(base, declared, origin, source as unknown as Record<string, unknown>, index);
  if (kind === "provider") {
    const baseDetail = "The provider owns its prompt and reports no delivery receipt; Orbyn makes no claim about what it included or whether the model used it. Originals are not retained.";
    return {
      ...base,
      key: "provider:" + index,
      name: "Provider context",
      origin: origin || "provider",
      evidence: "unknown",
      evidenceLabel: EVIDENCE_LEVEL_LABEL.unknown,
      tone: "muted",
      detail: "Context unavailable · " + (note ?? baseDetail),
    };
  }
  return {
    ...base,
    key: "source:" + kind + ":" + index,
    name: declared || kind || "Context source",
    origin: origin || "unknown origin",
    detail: (note ? note + " " : "") + "Evidence level " + EVIDENCE_LEVEL_LABEL[evidence] + "; no claim is made beyond the recorded evidence. " + HONEST_DELIVERY,
  };
}

/**
 * Pairs session instruction rows (display names only) with raw rows for the same attempt. The session
 * record preserves source order, so rows that share a basename pair in order only when both sides
 * have the same count for that basename; an ambiguous or incomplete pairing is skipped, never guessed.
 */
function instructionMatchMap(raw: ContextEvidence, rows: readonly ContextSourceRow[]): Map<number, ContextSourceRow> {
  const matches = new Map<number, ContextSourceRow>();
  const rawByBase = new Map<string, ContextSourceRow[]>();
  for (const entry of raw.rows) {
    if (entry.kind !== "instruction") continue;
    const name = basename(entry.name);
    const list = rawByBase.get(name);
    if (list) list.push(entry);
    else rawByBase.set(name, [entry]);
  }
  const sessionByBase = new Map<string, number[]>();
  rows.forEach((row, index) => {
    if (row.kind !== "instruction") return;
    const name = basename(row.name);
    const list = sessionByBase.get(name);
    if (list) list.push(index);
    else sessionByBase.set(name, [index]);
  });
  for (const [name, indexes] of sessionByBase) {
    const candidates = rawByBase.get(name) ?? [];
    if (candidates.length !== indexes.length) continue;
    indexes.forEach((rowIndex, position) => matches.set(rowIndex, candidates[position]!));
  }
  return matches;
}

function sameAttempt(context: SessionContext, raw: ContextEvidence): boolean {
  const left = context.attempt_id?.trim() ?? null;
  const right = raw.attempt?.trim() ?? null;
  return left !== null && right !== null && left === right;
}

/**
 * Builds the context reading from the session view's service-attested record. Raw loaded events for
 * the same attempt may add detail the session record omits (instruction paths/scope, omission
 * reasons, inventory completeness, restore counts); a different attempt is never merged. The
 * record is metadata only: no file body or prompt text is reconstructed.
 */
export function contextEvidenceFromSession(
  context: SessionContext,
  raw?: ContextEvidence | null,
): ContextEvidence {
  const omitted = safePaths(context.omitted ?? []);
  const rows = (context.sources ?? [])
    .map((source, index) => sessionSourceRow(source, index, omitted, context))
    .filter((row): row is ContextSourceRow => row !== null);
  const instructionsComplete = context.instructions_complete === true;
  const recordedState = safeText(context.instructions_state ?? null, 40);
  const base: ContextEvidence = {
    hasInjection: true,
    attempt: safeText(context.attempt_id ?? null, 120),
    task: null,
    checkpoint: null,
    rows,
    instructionsComplete,
    instructionsState: recordedState ?? (instructionsComplete ? "complete" : "partial"),
    instructionChanges: { added: [], changed: [], removed: [], omitted },
    afterCompaction: context.after_compaction === true,
    restoreNote: null,
    restoreRequired: safeList(context.required_restored ?? [], 60),
    restoredInstructionPaths: [],
    toolCallsReplayed: null,
    skillBodiesRedelivered: null,
    contextSent: context.context_sent === true,
    providerConfirmed: "unknown",
    sourceCount: rows.length,
    at: context.at ?? null,
    engine: safeText(context.engine ?? null, 60),
    schema: typeof context.schema === "number" ? context.schema : null,
    omitted,
    source: "session",
    enriched: false,
  };
  if (!raw || !raw.hasInjection || !sameAttempt(context, raw)) return base;
  const instructionMatches = instructionMatchMap(raw, rows);
  const enrichedRows = rows.map((row, index) => {
    if (row.kind === "instruction") {
      const match = instructionMatches.get(index);
      if (!match) return row;
      return {
        ...row,
        // The raw event carries the full relative path and scope; show them when the attempt matches.
        name: match.name,
        origin: match.origin,
        detail: match.detail,
        digest: row.digest ?? match.digest,
        unchanged: row.unchanged || match.unchanged,
        omitted: row.omitted || match.omitted,
        included: row.included ?? match.included,
        bytes: row.bytes ?? match.bytes,
        required: row.required.length > 0 ? row.required : match.required,
        note: row.note ?? match.note,
      };
    }
    if (row.kind === "skills") {
      const match = raw.rows.find((entry) => entry.kind === "skills");
      if (!match) return row;
      return {
        ...row,
        detail: match.detail,
        count: row.count ?? match.count,
        required: row.required.length > 0 ? row.required : match.required,
        included: row.included ?? match.included,
        note: row.note ?? match.note,
        ...(match.selected && match.selected.length > 0 ? { selected: match.selected } : {}),
        ...(match.selectedOmitted ? { selectedOmitted: match.selectedOmitted } : {}),
      };
    }
    if (row.kind === "context") {
      const match = raw.rows.find((entry) => entry.kind === "context");
      return match && !row.note && match.note ? { ...row, note: match.note } : row;
    }
    return row;
  });
  return {
    ...base,
    rows: enrichedRows,
    checkpoint: raw.checkpoint,
    task: raw.task,
    instructionChanges: raw.instructionChanges,
    restoreNote: raw.restoreNote,
    restoredInstructionPaths: raw.restoredInstructionPaths,
    toolCallsReplayed: raw.toolCallsReplayed,
    skillBodiesRedelivered: raw.skillBodiesRedelivered,
    providerConfirmed: raw.providerConfirmed,
    sourceCount: enrichedRows.length,
    enriched: true,
  };
}
