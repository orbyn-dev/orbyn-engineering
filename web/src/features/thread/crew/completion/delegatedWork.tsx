// G11: structural delegated-work/completion status for the Chief thread. One derived status object
// feeds both the Chief reply footer and the Session panel section, so counts cannot diverge.
// Wire mirror for W5's SessionDelegatedWork until the generated TS lands; the parser accepts the
// agreed field names plus safe aliases so a rename does not break the UI.
import { CircleAlert, CircleCheck } from "lucide-react";
import { useEffect, useId, useState } from "react";
import { asRecord, safeText } from "../explain/evidenceFormat";
import "./delegatedWork.css";

export type DelegatedWorkState = "open" | "complete" | "none" | "unknown";

export interface DelegatedWorkCounts {
  runningWorkers: number | null;
  waitingWorkers: number | null;
  openTasks: number | null;
  awaitingVerification: number | null;
  blocked: number | null;
  ready: number | null;
  queuedDirectMessages: number | null;
  runningJobs: number | null;
}

export interface DelegatedWorkStatus {
  state: DelegatedWorkState;
  /** The raw W5 contract state, exposed in DOM hooks for contract parity. */
  rawState: "work_remaining" | "complete" | "none" | "unknown";
  counts: DelegatedWorkCounts | null;
  unknownReason: string | null;
  replyFinished: boolean | null;
  replyRunId: string | null;
  replyFinishedAt: string | null;
  note: string | null;
  /** RFC3339 derivation time reported by W5's delegated_work.at. */
  at: string | null;
}

const COUNT_KEYS: ReadonlyArray<{ key: keyof DelegatedWorkCounts; attr: string; json: string; aliases: readonly string[] }> = [
  { key: "runningWorkers", attr: "workers-running", json: "running_workers", aliases: ["running_workers", "workers_running", "runningWorkers"] },
  { key: "waitingWorkers", attr: "waiting-workers", json: "waiting_workers", aliases: ["waiting_workers", "waitingWorkers"] },
  { key: "openTasks", attr: "open-tasks", json: "open_tasks", aliases: ["open_tasks", "openTasks"] },
  { key: "awaitingVerification", attr: "awaiting-verification", json: "awaiting_verification", aliases: ["awaiting_verification", "awaitingVerification"] },
  { key: "blocked", attr: "blocked", json: "blocked_tasks", aliases: ["blocked_tasks", "blockedTasks", "blocked"] },
  { key: "ready", attr: "ready", json: "ready_tasks", aliases: ["ready_tasks", "readyTasks", "ready"] },
  { key: "queuedDirectMessages", attr: "queued", json: "queued_direct_messages", aliases: ["queued_direct_messages", "queuedDirectMessages", "queued_items"] },
  { key: "runningJobs", attr: "jobs", json: "running_jobs", aliases: ["running_jobs", "runningJobs", "jobs"] },
];

const COUNT_ORDER: readonly (keyof DelegatedWorkCounts)[] = ["runningWorkers", "waitingWorkers", "openTasks", "awaitingVerification", "blocked", "ready", "queuedDirectMessages", "runningJobs"];

function countOf(value: unknown): number | null {
  if (typeof value === "bigint") return value >= 0n && value <= BigInt(Number.MAX_SAFE_INTEGER) ? Number(value) : null;
  return typeof value === "number" && Number.isFinite(value) && value >= 0 ? Math.floor(value) : null;
}

function textOf(value: unknown, max = 160): string | null {
  return typeof value === "string" && value.trim() ? safeText(value.trim(), max) : null;
}

function normalizeState(raw: unknown): DelegatedWorkState | null {
  if (typeof raw !== "string") return null;
  const key = raw.trim().toLowerCase().replace(/[\s-]+/g, "_");
  if (["work_remaining", "open", "incomplete", "in_progress", "running", "not_complete", "work_open"].includes(key)) return "open";
  if (["complete", "all_verified_complete", "all_verified", "verified_complete", "finished_verified", "verified"].includes(key)) return "complete";
  if (["none", "no_delegated_work", "no_work", "empty", "no_delegation"].includes(key)) return "none";
  if (["unknown", "indeterminate", "unavailable"].includes(key)) return "unknown";
  return null;
}

function knownCounts(source: Record<string, unknown> | null): { counts: DelegatedWorkCounts; known: boolean } {
  const result: DelegatedWorkCounts = { runningWorkers: null, waitingWorkers: null, openTasks: null, awaitingVerification: null, blocked: null, ready: null, queuedDirectMessages: null, runningJobs: null };
  let known = false;
  if (source) {
    for (const entry of COUNT_KEYS) {
      for (const alias of entry.aliases) {
        if (source[alias] !== undefined) {
          const value = countOf(source[alias]);
          if (value !== null) {
            result[entry.key] = value;
            known = true;
            break;
          }
        }
      }
    }
  }
  return { counts: result, known };
}

/**
 * Reads the derived delegated-work status from a session view (W5's field; aliases tolerated).
 * Returns null when the read model carries no delegated-work status at all, so older payloads and
 * non-Chief threads do not grow a speculative section or footer.
 */
export function delegatedWorkOf(view: unknown): DelegatedWorkStatus | null {
  const root = asRecord(view);
  if (!root) return null;
  const raw = root.delegated_work ?? root.delegatedWork ?? root.completion ?? root.work_status ?? null;
  if (raw === null || raw === undefined) return null;
  if (typeof raw === "string") {
    const state = normalizeState(raw);
    if (!state) return null;
    return {
      state,
      rawState: state === "open" ? "work_remaining" : state,
      counts: state === "unknown" ? null : { runningWorkers: 0, waitingWorkers: 0, openTasks: 0, awaitingVerification: 0, blocked: 0, ready: 0, queuedDirectMessages: 0, runningJobs: 0 },
      unknownReason: null,
      replyFinished: null,
      replyRunId: null,
      replyFinishedAt: null,
      note: null,
      at: null,
    };
  }
  const body = asRecord(raw);
  if (!body) return null;
  const countsSource = asRecord(body.counts) ?? body;
  const { counts, known } = knownCounts(countsSource);
  const explicit = normalizeState(body.state ?? body.status ?? body.completion_state);
  const allVerified = body.all_verified_complete === true || body.verified_complete === true;
  const noDelegated = body.no_delegated_work === true || body.has_delegated_work === false || body.no_work === true;
  const unknown = body.unknown === true;
  const anyCount = COUNT_ORDER.some((key) => (counts[key] ?? 0) > 0);
  let state: DelegatedWorkState;
  if (explicit) state = explicit;
  else if (allVerified) state = "complete";
  else if (unknown) state = "unknown";
  else if (noDelegated) state = "none";
  else if (known) state = anyCount ? "open" : "unknown";
  else state = "unknown";
  // W5: counts are 0 for untrusted/scratch unknown; unknown never claims counts here; complete/none are
  // known zero counts when reported. Open needs reported counts.
  const resolvedCounts = state === "unknown" ? null
    : known ? counts
      : state === "open" ? counts
        : { runningWorkers: 0, waitingWorkers: 0, openTasks: 0, awaitingVerification: 0, blocked: 0, ready: 0, queuedDirectMessages: 0, runningJobs: 0 };
  const reply = asRecord(body.reply ?? body.last_reply ?? body.reply_status);
  const replyFinishedRaw = reply?.finished ?? reply?.done ?? body.reply_finished ?? body.replyFinished;
  const replyFinished = typeof replyFinishedRaw === "boolean" ? replyFinishedRaw : null;
  return {
    state,
    rawState: state === "open" ? "work_remaining" : state,
    counts: resolvedCounts,
    unknownReason: textOf(body.reason ?? body.unknown_reason ?? body.unknownReason, 120),
    replyFinished,
    replyRunId: textOf(reply?.run_id ?? reply?.runId ?? body.reply_run_id ?? body.replyRunId, 120),
    replyFinishedAt: textOf(reply?.finished_at ?? reply?.finishedAt ?? body.reply_finished_at, 60),
    note: textOf(body.note, 300),
    at: textOf(body.at, 60),
  };
}

function plural(count: number, singular: string, pluralForm?: string): string {
  return count + " " + (count === 1 ? singular : (pluralForm ?? singular + "s"));
}

/** Ordered count phrases; zero and unknown counts are omitted. */
export function delegatedWorkSegments(counts: DelegatedWorkCounts | null): string[] {
  if (!counts) return [];
  const segments: string[] = [];
  if (counts.runningWorkers !== null && counts.runningWorkers > 0) segments.push(plural(counts.runningWorkers, "worker running", "workers running"));
  if (counts.waitingWorkers !== null && counts.waitingWorkers > 0) segments.push(plural(counts.waitingWorkers, "worker waiting", "workers waiting"));
  if (counts.openTasks !== null && counts.openTasks > 0) segments.push(plural(counts.openTasks, "open task"));
  if (counts.awaitingVerification !== null && counts.awaitingVerification > 0) segments.push(plural(counts.awaitingVerification, "awaiting verification"));
  if (counts.blocked !== null && counts.blocked > 0) segments.push(plural(counts.blocked, "blocked task"));
  if (counts.ready !== null && counts.ready > 0) segments.push(plural(counts.ready, "ready task"));
  if (counts.queuedDirectMessages !== null && counts.queuedDirectMessages > 0) segments.push(plural(counts.queuedDirectMessages, "queued message"));
  if (counts.runningJobs !== null && counts.runningJobs > 0) segments.push(plural(counts.runningJobs, "job running", "jobs running"));
  return segments;
}

/** Panel copy (the section heading supplies the subject). */
export function delegatedWorkPanelText(status: DelegatedWorkStatus): string {
  switch (status.state) {
    case "open": {
      const segments = delegatedWorkSegments(status.counts);
      return segments.length > 0 ? "Work still open — " + segments.join(" · ") : "Work still open — counts not reported";
    }
    case "complete": return "All delegated work finished and verified";
    case "none": return "No delegated work";
    case "unknown": return "Delegated work state unknown";
  }
}

/** Reply footer copy (prefix keeps the latest-reply context explicit; complete/none/unknown are never "Done"). */
export function delegatedWorkReplyText(status: DelegatedWorkStatus): string {
  switch (status.state) {
    case "open": {
      const segments = delegatedWorkSegments(status.counts);
      if (segments.length === 0) return "Last reply finished · Work still open — counts not reported";
      return "Last reply finished · Work still open — " + segments.join(" · ");
    }
    case "complete": return "Last reply finished · All delegated work finished and verified";
    case "none": return "Last reply finished · No delegated work";
    case "unknown": return "Last reply finished · Delegated work state unknown";
  }
}

function unknownReasonLabel(reason: string): string {
  switch (reason) {
    case "untrusted_project": return "project is not trusted";
    case "scratch_thread": return "scratch threads do not report delegated work";
    case "data_incomplete": return "required data is incomplete or truncated";
    default: return reason;
  }
}

export function delegatedWorkDetail(status: DelegatedWorkStatus): string {
  switch (status.state) {
    case "open": return "";
    case "complete": return "No worker is running, no task is open, and every completed task is verified.";
    case "none": return "This thread has no delegated workers, shared tasks, background jobs or queued work.";
    case "unknown": return "The session record does not report delegated-work status; nothing is inferred."
      + (status.unknownReason ? " Reason: " + unknownReasonLabel(status.unknownReason) + "." : "");
  }
}

/** Shared DOM attributes for both surfaces; counts are a JSON string when known and omitted when unknown. */
export function delegatedWorkAttrs(status: DelegatedWorkStatus, surface: "reply" | "session"): Record<string, string> {
  const attrs: Record<string, string> = {
    ["data-g11-" + surface + "-status"]: "true",
    "data-g11-surface": surface,
    "data-delegated-work": status.rawState,
    "data-g11-state": status.state,
    "data-delegated-work-state": status.rawState,
  };
  if (status.at) attrs["data-g11-at"] = status.at;
  if (status.counts) {
    const known: Record<string, number> = {};
    for (const entry of COUNT_KEYS) {
      const value = status.counts[entry.key];
      if (value !== null) {
        known[entry.json] = value;
        attrs["data-g11-" + entry.attr] = String(value);
      }
    }
    attrs["data-g11-counts"] = JSON.stringify(known);
  }
  if (status.state === "unknown" && status.unknownReason) attrs["data-g11-unknown-reason"] = status.unknownReason;
  return attrs;
}

type RunSpanLike = {
  startedAt?: string;
  endedAt?: string | null;
  chiefSilentHandoff?: boolean;
};

function latestFinishedRunId(runs: Readonly<Record<string, RunSpanLike>> | undefined): string | null {
  if (!runs) return null;
  let bestId: string | null = null;
  let bestTs = "";
  for (const [id, span] of Object.entries(runs)) {
    if (!span || span.endedAt == null) continue;
    const stamp = span.endedAt || span.startedAt || "";
    if (bestId === null || stamp >= bestTs) {
      bestId = id;
      bestTs = stamp;
    }
  }
  return bestId;
}

/**
 * Finds the finished Chief reply the footer belongs to: the last message must be a finished
 * assistant reply (a newer user message means a new turn, so no footer), and W5's optional reply
 * run id, when present, must match it. Returns null while streaming, when no reply finished, or
 * when the latest finished run was a silent Chief handoff with no visible reply (unless W5
 * explicitly targets an earlier reply run).
 */
export function replyFooterTargetOf(
  items: readonly { kind: string; key: string; role?: string; done?: boolean; runId?: string | null; implicitRunId?: string }[],
  status: DelegatedWorkStatus,
  chiefRunActive = false,
  runs?: Readonly<Record<string, RunSpanLike>>,
  lastRunSilentHandoff = false,
): { itemKey: string; runId: string | null } | null {
  // W5: attach to the latest finished Chief reply; while a Chief run is active/streaming there is no footer.
  if (chiefRunActive) return null;
  if (status.replyFinished === false) return null;
  const runOf = (item: { runId?: string | null; implicitRunId?: string }): string | null =>
    item.runId ?? item.implicitRunId ?? null;
  const messages = items.filter((item) => item.kind === "message");
  const last = messages[messages.length - 1];
  if (!last || last.role !== "assistant" || last.done !== true) return null;
  const latestFinished = latestFinishedRunId(runs);
  const latestSilent = Boolean(latestFinished && runs?.[latestFinished]?.chiefSilentHandoff === true);
  if (latestSilent) {
    const latestHasReply = messages.some((item) => item.role === "assistant" && runOf(item) === latestFinished);
    if (!latestHasReply) {
      if (!status.replyRunId || status.replyRunId === latestFinished) return null;
      const match = [...messages].reverse().find((item) => item.role === "assistant" && item.done === true && runOf(item) === status.replyRunId);
      return match ? { itemKey: match.key, runId: runOf(match) } : null;
    }
  } else if (lastRunSilentHandoff && !status.replyRunId) {
    return null;
  }
  if (status.replyRunId && runOf(last) !== status.replyRunId) {
    const match = [...messages].reverse().find((item) => item.role === "assistant" && item.done === true && runOf(item) === status.replyRunId);
    return match ? { itemKey: match.key, runId: runOf(match) } : null;
  }
  return { itemKey: last.key, runId: runOf(last) };
}

/** Chief reply footer row, rendered directly under the finished Chief reply for open, complete, or unknown delegated work. */
export function G11ReplyFooter({
  status,
  replyKey,
  replyRunId,
  onOpenSession,
}: {
  status: DelegatedWorkStatus;
  replyKey: string;
  replyRunId: string | null;
  onOpenSession?: () => void;
}) {
  const [expanded, setExpanded] = useState(false);
  const breakdownId = useId();
  useEffect(() => { setExpanded(false); }, [replyKey]);
  if (status.state === "none") return null;
  const segments = status.state === "open" ? delegatedWorkSegments(status.counts) : [];
  const hasBreakdown = segments.length > 3;
  const summaryText = hasBreakdown
    ? "Last reply finished · Work still open — " + segments.slice(0, 2).join(" · ")
    : delegatedWorkReplyText(status);
  const icon = status.state === "unknown"
    ? <CircleAlert size={14} aria-hidden />
    : status.state === "complete"
      ? <CircleCheck size={14} aria-hidden />
      : null;
  return (
    <div
      className="crew-g11-reply"
      role="status"
      aria-atomic="true"
      data-g11-reply-key={replyKey}
      data-g11-reply-run={replyRunId ?? undefined}
      {...delegatedWorkAttrs(status, "reply")}
    >
      <div className="crew-g11-reply-row">
        {icon}
        <span className="crew-g11-reply-text" data-g11-status-text="true">{summaryText}</span>
        {hasBreakdown || onOpenSession ? (
          <span className="crew-g11-reply-actions">
            {hasBreakdown ? (
              <button
                type="button"
                className="crew-g11-reply-action"
                aria-expanded={expanded}
                aria-controls={breakdownId}
                onClick={() => setExpanded((open) => !open)}
              >
                {expanded ? "Hide counts" : `All ${segments.length} counts`}
              </button>
            ) : null}
            {onOpenSession ? (
              <button type="button" className="crew-g11-reply-action" onClick={onOpenSession}>
                Session details
              </button>
            ) : null}
          </span>
        ) : null}
      </div>
      {hasBreakdown && expanded ? (
        <ul
          id={breakdownId}
          className="crew-g11-breakdown"
          aria-label="Open delegated work counts"
          data-g11-breakdown-for={replyKey}
        >
          {segments.map((segment) => (
            <li key={segment}>{segment}</li>
          ))}
        </ul>
      ) : null}
    </div>
  );
}

/** Session panel Delegated work section; shares the derived status and count object with the reply footer. */
export function DelegatedWorkSection({ view }: { view: unknown }) {
  const status = delegatedWorkOf(view);
  if (!status) return null;
  const detail = delegatedWorkDetail(status);
  return (
    <section className="crew-sp-section crew-g11-section" aria-label="Delegated work" {...delegatedWorkAttrs(status, "session")}>
      <div className="crew-sp-section-head">
        <b>Delegated work</b>
      </div>
      <div className="crew-g11-body">
        <p className="crew-g11-text" data-g11-status-text="true">{delegatedWorkPanelText(status)}</p>
        {detail ? <small className="crew-g11-detail">{detail}</small> : null}
        {status.note ? <small className="crew-g11-note">{status.note}</small> : null}
      </div>
    </section>
  );
}
