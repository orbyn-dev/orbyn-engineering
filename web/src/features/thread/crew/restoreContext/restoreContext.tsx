// K9-a: person-selected restoration of recorded context. Metadata only: candidates carry redacted
// previews (never bodies); state/events/Explain rows carry refs, digests and byte counts, never text.
// Local wire mirrors until W5's generated session_context_restore TS lands; swap on merge.
import { ApiFailure, request } from "../../../../api/client";
import { asRecord, safeText } from "../explain/evidenceFormat";
import { shortClock } from "../session/sessionFormat";
import "./restoreContext.css";

export type RestoreState = "requested" | "applied" | "cancelled" | "unavailable" | "superseded";

export const RESTORE_NOTE = "Included once in the next run. Summaries only; tool calls aren’t replayed.";
export const RESTORE_EXPLAINER = "Pick recorded items to include in the next worker run.";
export const RESTORE_RECORDED_ONLY = "Summaries only; tool calls aren’t replayed.";
export const RESTORE_PLAN_NOTE = "Restored at most once per episode.";
export const RESTORE_INSTRUCTION_NOTE = "Re-reads the current checkout file at run start.";
export const RESTORE_SECRET_NOTE = "Secret-bearing items are omitted.";

export const RESTORE_LIMITS = { items: 8, itemBytes: 4096, blockBytes: 12288 } as const;

export interface RestoreItem {
  id: string;
  ref: string;
  kind: string;
  label: string | null;
  source: string | null;
  sourceDigest: string | null;
  bytes: number | null;
}

export interface RestoreSummary {
  state: RestoreState;
  episode: string;
  selectionId: string;
  actor: string | null;
  requestedAt: string | null;
  appliedAt: string | null;
  itemCount: number;
  bytes: number;
  items: RestoreItem[];
  reason: string | null;
  note: string;
}

export interface RestoreCandidate {
  id: string;
  kind: string;
  source: string;
  ref: string;
  label: string | null;
  preview: string | null;
  bytes: number;
  sourceDigest: string;
  at: string | null;
  role: string | null;
  selectable: boolean;
  reason: string | null;
}

export interface RestoreCandidates {
  workerThreadId: string;
  episode: string;
  candidates: RestoreCandidate[];
  total: number;
  truncated: boolean;
  secretOmitted: number;
}

export interface RestoreSelectionInput {
  id: string;
  sourceDigest: string;
}

const STATES: readonly RestoreState[] = ["requested", "applied", "cancelled", "unavailable", "superseded"];
const q = encodeURIComponent;

function stateOf(value: unknown): RestoreState | null {
  return typeof value === "string" && (STATES as readonly string[]).includes(value) ? (value as RestoreState) : null;
}

function numberOrNull(value: unknown): number | null {
  // Generated u64 fields are typed bigint; JSON delivers numbers. Accept both.
  if (typeof value === "bigint") return value >= 0n && value <= BigInt(Number.MAX_SAFE_INTEGER) ? Number(value) : null;
  return typeof value === "number" && Number.isFinite(value) && value >= 0 ? Math.floor(value) : null;
}

function textOf(value: unknown, max = 160): string | null {
  return typeof value === "string" && value.trim() ? safeText(value.trim(), max) : null;
}

function digestOf(value: unknown): string | null {
  const text = textOf(value, 80);
  return text ? text.replace(/^sha256:/i, "").toLowerCase() : null;
}

export function digestPrefix(value: string | null | undefined): string {
  if (!value) return "digest not reported";
  const clean = value.replace(/^sha256:/i, "");
  return clean.length <= 14 ? "sha256:" + clean : "sha256:" + clean.slice(0, 8) + "…" + clean.slice(-4);
}

export function restoreBytesText(bytes: number | null | undefined): string {
  return bytes === null || bytes === undefined ? "bytes not reported" : bytes.toLocaleString("en-US") + " bytes";
}

function itemOf(raw: unknown): RestoreItem | null {
  const body = asRecord(raw as never);
  if (!body) return null;
  const id = textOf(body.id, 200);
  const kind = textOf(body.kind, 40);
  if (!id || !kind) return null;
  return {
    id,
    ref: textOf(body.ref, 200) ?? id,
    kind,
    label: textOf(body.label, 160),
    source: textOf(body.source, 40),
    sourceDigest: digestOf(body.source_digest),
    bytes: numberOrNull(body.bytes),
  };
}

function itemsOf(value: unknown): RestoreItem[] {
  if (!Array.isArray(value)) return [];
  const items: RestoreItem[] = [];
  for (const raw of value) {
    if (items.length >= 40) break;
    const item = itemOf(raw);
    if (item) items.push(item);
  }
  return items;
}

/** Reads W5's SessionWorker.context_restore (latest selection for the worker's current episode). */
export function restoreSummaryOf(worker: unknown): RestoreSummary | null {
  const body = asRecord(worker);
  const value = asRecord(body?.context_restore);
  if (!value) return null;
  const state = stateOf(value.state);
  const episode = textOf(value.episode, 80);
  const selectionId = textOf(value.selection_id, 120);
  if (!state || !episode || !selectionId) return null;
  const items = itemsOf(value.items);
  return {
    state,
    episode,
    selectionId,
    actor: textOf(value.actor, 20),
    requestedAt: textOf(value.requested_at, 60),
    appliedAt: textOf(value.applied_at, 60),
    itemCount: numberOrNull(value.item_count) ?? items.length,
    bytes: numberOrNull(value.bytes) ?? items.reduce((sum, item) => sum + (item.bytes ?? 0), 0),
    items,
    reason: textOf(value.reason, 60),
    note: textOf(value.note, 500) ?? RESTORE_NOTE,
  };
}

/** Fallback for the audit event when a read model has not surfaced context_restore yet. */
export function restoreFromEvents(events: readonly { thread_id?: string; ts?: string; event: { type: string; name?: string; value?: unknown } }[], workerThreadId?: string | null): RestoreSummary | null {
  let latest: RestoreSummary | null = null;
  for (const wire of events) {
    if (wire.event.type !== "CUSTOM" || wire.event.name !== "crew.context_restore") continue;
    if (workerThreadId && wire.thread_id !== workerThreadId) continue;
    const body = asRecord(wire.event.value as never);
    if (!body) continue;
    const state = stateOf(body.state);
    const episode = textOf(body.episode, 80);
    const selectionId = textOf(body.selection_id, 120);
    if (!state || !episode || !selectionId) continue;
    const rawItems = Array.isArray(body.items) ? body.items : [];
    const items: RestoreItem[] = [];
    for (const raw of rawItems) {
      const item = itemOf(raw);
      if (item) items.push(item);
    }
    const at = textOf(body.at, 60) ?? wire.ts ?? null;
    latest = {
      state,
      episode,
      selectionId,
      actor: textOf(body.actor, 20),
      requestedAt: at,
      appliedAt: state === "applied" ? at : null,
      itemCount: numberOrNull(body.item_count) ?? items.length,
      bytes: numberOrNull(body.bytes) ?? items.reduce((sum, item) => sum + (item.bytes ?? 0), 0),
      items,
      reason: textOf(body.reason, 60),
      note: RESTORE_NOTE,
    };
  }
  return latest;
}

export function restoreSummaryFor(worker: unknown, events: readonly { thread_id?: string; ts?: string; event: { type: string; name?: string; value?: unknown } }[], workerThreadId?: string | null): RestoreSummary | null {
  return restoreSummaryOf(worker) ?? restoreFromEvents(events, workerThreadId);
}

function candidateOf(raw: unknown): RestoreCandidate | null {
  const body = asRecord(raw as never);
  if (!body) return null;
  const id = textOf(body.id, 200);
  const kind = textOf(body.kind, 40);
  const source = textOf(body.source, 40);
  const ref = textOf(body.ref, 200);
  const digest = digestOf(body.source_digest);
  const bytes = numberOrNull(body.bytes);
  if (!id || !kind || !source || !ref || !digest || bytes === null) return null;
  return {
    id,
    kind,
    source,
    ref,
    label: textOf(body.label, 160),
    preview: textOf(body.preview, 160),
    bytes,
    sourceDigest: digest,
    at: textOf(body.at, 60),
    role: textOf(body.role, 20),
    selectable: body.selectable === true,
    reason: textOf(body.reason, 40),
  };
}

export function restoreCandidatesOf(value: unknown): RestoreCandidates | null {
  const body = asRecord(value as never);
  if (!body) return null;
  const workerThreadId = textOf(body.worker_thread_id, 160);
  const episode = textOf(body.episode, 80);
  if (!workerThreadId || !episode || !Array.isArray(body.candidates)) return null;
  const candidates: RestoreCandidate[] = [];
  for (const raw of body.candidates) {
    if (candidates.length >= 40) break;
    const candidate = candidateOf(raw);
    if (candidate) candidates.push(candidate);
  }
  return {
    workerThreadId,
    episode,
    candidates,
    total: numberOrNull(body.total) ?? candidates.length,
    truncated: body.truncated === true,
    secretOmitted: numberOrNull(body.secret_omitted) ?? 0,
  };
}

// ---------------------------------------------------------------------------------------------
// Copy and grouping
// ---------------------------------------------------------------------------------------------

export const RESTORE_GROUP_ORDER = ["messages", "decisions", "approvals", "verification", "summary", "tool_results", "plan", "instructions", "other"] as const;
export type RestoreGroup = (typeof RESTORE_GROUP_ORDER)[number];
export const RESTORE_GROUP_LABEL: Record<RestoreGroup, string> = {
  messages: "Messages",
  decisions: "Decisions",
  approvals: "Approvals",
  verification: "Verification",
  summary: "Compaction summary",
  tool_results: "Tool results",
  plan: "Worker plan",
  instructions: "Instruction files",
  other: "Other recorded items",
};

export function restoreGroupOf(kind: string): RestoreGroup {
  if (kind === "user_text" || kind === "assistant_text") return "messages";
  if (kind === "decision") return "decisions";
  if (kind === "approval") return "approvals";
  if (kind === "verification") return "verification";
  if (kind === "compaction_summary") return "summary";
  if (kind === "tool_result") return "tool_results";
  if (kind === "plan_snapshot") return "plan";
  if (kind === "instruction") return "instructions";
  return "other";
}

const KIND_LABEL: Record<string, string> = {
  assistant_text: "Assistant message",
  user_text: "User message",
  tool_result: "Tool result",
  decision: "Decision",
  approval: "Approval",
  verification: "Verification",
  compaction_summary: "Compaction summary",
  plan_snapshot: "Worker plan snapshot",
  instruction: "Instruction file",
};

export function restoreKindLabel(kind: string): string {
  return KIND_LABEL[kind] ?? "Recorded item";
}

const SOURCE_LABEL: Record<string, string> = {
  thread_message: "Thread message",
  event: "Recorded event",
  decision: "Recorded decision",
  approval: "Recorded approval",
  verification: "Verification evidence",
  plan: "Recorded plan",
  instruction: "Current checkout",
};

export function restoreSourceLabel(source: string | null): string {
  return source ? (SOURCE_LABEL[source] ?? source) : "source not reported";
}

export function restoreStateTitle(state: RestoreState): string {
  switch (state) {
    case "requested": return "Pending";
    case "applied": return "Applied";
    case "cancelled": return "Cancelled";
    case "unavailable": return "Unavailable";
    case "superseded": return "Superseded";
  }
}

function reasonShort(reason: string | null): string {
  switch (reason) {
    case "source_changed": return "recorded source changed (digest mismatch)";
    case "source_missing": return "recorded source missing";
    case "secret": return "secret-bearing item";
    case "too_large": return "selected item too large";
    case "episode_superseded": return "newer compaction episode";
    case "already_applied": return "already applied";
    case "already_restored": return "plan already restored";
    case "no_compaction": return "no completed compaction episode";
    default: return reason ?? "not restored";
  }
}

/** Short state line for worker rows and detail cards (full sentences live in the dialog/Explain). */
export function restoreStateLine(restore: RestoreSummary): string {
  switch (restore.state) {
    case "requested": return "Pending · applies once at the next run start";
    case "applied": return "Applied" + (shortClock(restore.appliedAt) ? " " + shortClock(restore.appliedAt) : "") + " · delivered once to the next run";
    case "cancelled": return "Cancelled · no run effect";
    case "unavailable": return "Unavailable · " + reasonShort(restore.reason);
    case "superseded": return "Superseded · a newer compaction episode replaced this selection";
  }
}

/** State detail without repeating the state title when a heading or pill already names it. */
export function restoreStateBody(restore: RestoreSummary): string {
  switch (restore.state) {
    case "requested":
      return "Included once in the next run.";
    case "applied": {
      const at = shortClock(restore.appliedAt);
      return (at ? "Delivered " + at + " · " : "Delivered · ") + "included once in the run.";
    }
    case "cancelled":
      return "No run effect.";
    case "unavailable": {
      const reason = reasonLong(restore.reason);
      return reason.charAt(0).toUpperCase() + reason.slice(1) + ".";
    }
    case "superseded":
      return "Replaced by a newer compaction episode.";
  }
}

/** State-accurate provenance note: only pending selections promise inclusion in the next run. */
export function restoreStateNote(restore: RestoreSummary): string {
  switch (restore.state) {
    case "requested":
      return restore.note;
    case "applied":
      return "Selected recorded context was restored once into that worker run. It is recorded data, not instructions or permissions; provider history is untouched and no tool calls are replayed; the provider may or may not have retained or used it.";
    case "cancelled":
      return "Selection cancelled. Nothing was restored and nothing is queued for the next worker run. Provider history is untouched and no tool calls are replayed.";
    case "unavailable":
      return "Selection unavailable. Nothing was restored and nothing is queued for the next worker run. Provider history is untouched and no tool calls are replayed.";
    case "superseded":
      return "Selection superseded by a newer compaction episode. Nothing was restored and nothing is queued for the next worker run. Provider history is untouched and no tool calls are replayed.";
  }
}

/** Full honest state copy for the dialog state panel and Explain. */
export function restoreStateDetail(restore: RestoreSummary): string {
  switch (restore.state) {
    case "requested":
      return "Pending · included once in the next run.";
    case "applied":
      return "Applied" + (shortClock(restore.appliedAt) ? " " + shortClock(restore.appliedAt) : "") + " · included once in the run.";
    case "cancelled":
      return "Cancelled · no run effect.";
    case "unavailable":
      return "Unavailable · " + reasonLong(restore.reason) + ".";
    case "superseded":
      return "Superseded · replaced by a newer compaction episode.";
  }
}

function reasonLong(reason: string | null): string {
  switch (reason) {
    case "source_changed": return "the recorded source changed (digest mismatch)";
    case "source_missing": return "the recorded source is missing";
    case "secret": return "a selected item is secret-bearing";
    case "too_large": return "a selected item is too large";
    case "episode_superseded": return "a newer compaction episode replaced this selection";
    case "already_applied": return "this selection was already applied";
    case "already_restored": return "the worker plan was already restored for this episode";
    case "no_compaction": return "no completed compaction episode is available";
    default: return "the selection could not be restored" + (reason ? " (" + reasonShort(reason) + ")" : "");
  }
}

/** Renders the metadata-only cap errors; nothing is ever trimmed. */
export function restoreSelectionErrors(candidates: readonly RestoreCandidate[]): Array<{ kind: "items" | "item" | "block"; message: string }> {
  const errors: Array<{ kind: "items" | "item" | "block"; message: string }> = [];
  if (candidates.length > RESTORE_LIMITS.items) {
    errors.push({ kind: "items", message: "Selection has " + candidates.length + " items; the limit is " + RESTORE_LIMITS.items + " items. Nothing was trimmed." });
  }
  for (const candidate of candidates) {
    if (candidate.bytes > RESTORE_LIMITS.itemBytes) {
      errors.push({ kind: "item", message: restoreKindLabel(candidate.kind) + " " + candidate.ref + " is " + restoreBytesText(candidate.bytes) + "; the limit is 4,096 bytes per item. Nothing was trimmed." });
    }
  }
  const total = candidates.reduce((sum, candidate) => sum + candidate.bytes, 0);
  if (total > RESTORE_LIMITS.blockBytes) {
    errors.push({ kind: "block", message: "Selection is " + restoreBytesText(total) + "; the limit is 12,288 bytes. Nothing was trimmed." });
  }
  return errors;
}

export function restoreCandidateNote(candidate: RestoreCandidate): string | null {
  if (candidate.selectable) {
    if (candidate.kind === "plan_snapshot") return RESTORE_PLAN_NOTE;
    if (candidate.kind === "instruction") return RESTORE_INSTRUCTION_NOTE;
    return null;
  }
  if (candidate.reason === "too_large") return "Omitted · item is " + restoreBytesText(candidate.bytes) + "; the limit is 4,096 bytes. Nothing was trimmed.";
  if (candidate.reason === "already_restored") return "Unavailable · the worker plan was already restored for this episode.";
  if (candidate.reason === "secret") return "Omitted · secret-bearing recorded item";
  return "Unavailable · not selectable for this episode.";
}

// ---------------------------------------------------------------------------------------------
// API (Local person routes; no run effect)
// ---------------------------------------------------------------------------------------------

export function getRestoreCandidates(threadId: string, workerThreadId: string, signal?: AbortSignal): Promise<RestoreCandidates> {
  return request<unknown>(
    "GET",
    "/api/crew/threads/" + q(threadId) + "/session/restore/candidates?worker=" + q(workerThreadId),
    undefined,
    signal,
    { fresh: true },
  ).then((value) => {
    const parsed = restoreCandidatesOf(value);
    if (parsed?.workerThreadId !== workerThreadId) throw new ApiFailure("invalid_response", "The restore candidates response could not be read.", 502);
    return parsed;
  });
}

function selectionReply(value: unknown, input: { episode: string; selectionId: string }): RestoreSummary | null {
  const parsed = restoreSummaryOf({ context_restore: value });
  return parsed?.episode === input.episode && parsed.selectionId === input.selectionId ? parsed : null;
}

export function selectRestore(
  threadId: string,
  input: { workerThreadId: string; episode: string; selectionId: string; items: RestoreSelectionInput[] },
  signal?: AbortSignal,
): Promise<RestoreSummary> {
  return request<unknown>(
    "POST",
    "/api/crew/threads/" + q(threadId) + "/session/restore/select",
    { worker_thread_id: input.workerThreadId, episode: input.episode, selection_id: input.selectionId, items: input.items.map((item) => ({ id: item.id, source_digest: item.sourceDigest })) },
    signal,
  ).then((value) => {
    const parsed = selectionReply(value, input);
    if (!parsed) throw new ApiFailure("invalid_response", "The restore response could not be read; the selection may not have been saved.", 502);
    return parsed;
  });
}

export function cancelRestore(
  threadId: string,
  input: { workerThreadId: string; episode: string; selectionId: string },
  signal?: AbortSignal,
): Promise<RestoreSummary> {
  return request<unknown>(
    "POST",
    "/api/crew/threads/" + q(threadId) + "/session/restore/cancel",
    { worker_thread_id: input.workerThreadId, episode: input.episode, selection_id: input.selectionId },
    signal,
  ).then((value) => {
    const parsed = selectionReply(value, input);
    if (!parsed) throw new ApiFailure("invalid_response", "The cancel response could not be read; check the state before retrying.", 502);
    return parsed;
  });
}

// ---------------------------------------------------------------------------------------------
// Shared metadata-only item list (dialog state panel + Explain)
// ---------------------------------------------------------------------------------------------

export function RestoreItemsList({ restore, scope }: { restore: RestoreSummary; scope: "dialog" | "explain" }) {
  const time = shortClock(restore.appliedAt ?? restore.requestedAt) ?? "time unknown";
  if (restore.items.length === 0) {
    return <p className="crew-restore-empty-items" data-restore-items="empty">No selected item metadata is recorded for this state.</p>;
  }
  return (
    <ul className="crew-restore-items" data-restore-items={scope} aria-label="Selected recorded items">
      {restore.items.map((item) => (
        <li key={item.id + ":" + (item.sourceDigest ?? "")} className="crew-restore-item-row" data-restore-item-selected={item.id} data-restore-kind={item.kind}>
          <b>{restoreKindLabel(item.kind)}</b>
          <code className="crew-restore-ref">{item.ref}</code>
          <small>
            {digestPrefix(item.sourceDigest)} · {restoreBytesText(item.bytes)} · {restore.state === "applied" ? "delivered" : "selected"} {time}
          </small>
          {item.label ? <small>{item.label}</small> : null}
        </li>
      ))}
    </ul>
  );
}

/**
 * Explain Context section: "Restored from recorded context". Shows state, selected refs, digest
 * prefixes, byte counts and selection/applied time; never a raw body or a provider-history claim.
 */
export function RestoredContextSection({ restore }: { restore: RestoreSummary | null }) {
  if (!restore) return null;
  return (
    <section className="crew-restore-explained" data-restore-explained={restore.state} aria-label="Restored from recorded context">
      <div className="crew-restore-explained-head">
        <b>Restored from recorded context</b>
        <span className={"crew-restore-state-pill " + restore.state} data-restore-state={restore.state}>{restoreStateTitle(restore.state)}</span>
      </div>
      <p className="crew-restore-state-detail">{restoreStateBody(restore)}</p>
      <RestoreItemsList restore={restore} scope="explain" />
      <small className="crew-restore-note">{restoreStateNote(restore)}</small>
      <small className="crew-restore-note">Summaries only; tool calls aren’t replayed.</small>
    </section>
  );
}
