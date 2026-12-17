import type { CrewBotRole } from "../../../../generated/CrewBotRole";
import type { FileDiff } from "../../../../generated/FileDiff";
import type { SessionDeliverable } from "../../../../generated/SessionDeliverable";
import { safeRelativePath, safeText } from "../explain/evidenceFormat";
import { shortClock } from "../session/sessionFormat";

export type DeliverableStateKey = "verified" | "presented" | "changed" | "missing" | "moved" | "unknown";
export type DeliverableTone = "good" | "info" | "wait" | "bad" | "muted";

export interface DeliverableRow {
  key: string;
  path: string;
  taskId: string;
  attemptId: string;
  botId: string;
  botName: string;
  botRole: CrewBotRole;
  revision: string;
  revisionShort: string;
  digest: string;
  digestShort: string;
  size: number | null;
  state: DeliverableStateKey;
  stateLabel: string;
  tone: DeliverableTone;
  /** The recorded positive verification label; only ever set for a verified row. */
  evidence: string | null;
  detail: string;
  selectedBy: string;
  selectedByLabel: string;
  selectedAtClock: string | null;
  lastSeenClock: string | null;
  movedTo: string | null;
}

export interface DeliverableOutline {
  /** False when the session view did not report deliverables (older service payload). */
  known: boolean;
  rows: DeliverableRow[];
  verified: number;
  presented: number;
  changed: number;
  missing: number;
  moved: number;
}

const STATE_COPY: Record<DeliverableStateKey, { label: string; tone: DeliverableTone }> = {
  verified: { label: "Verified", tone: "good" },
  presented: { label: "Presented", tone: "info" },
  changed: { label: "Changed", tone: "wait" },
  missing: { label: "Missing", tone: "bad" },
  moved: { label: "Moved", tone: "wait" },
  unknown: { label: "State not reported", tone: "muted" },
};

/** Design frame crew-deliverables: the guarantee, verbatim in spirit. Intermediate logs stay in Activity. */
export const DELIVERABLE_GUARANTEE =
  "A presented file names the bot that produced it and the revision it was checked against. It never implies every intermediate log, scratch file or attempt is complete. A changed or missing file keeps its flag until a new verified pass. Intermediate logs stay in Activity.";

const EMPTY_OUTLINE: DeliverableOutline = { known: false, rows: [], verified: 0, presented: 0, changed: 0, missing: 0, moved: 0 };

function countOf(value: number | bigint | null | undefined): number | null {
  if (typeof value === "number" && Number.isFinite(value) && value >= 0) return value;
  if (typeof value === "bigint" && value >= 0n && value <= BigInt(Number.MAX_SAFE_INTEGER)) return Number(value);
  return null;
}

function digestShort(value: string): string {
  if (!value) return "sha256 Unknown";
  return value.length <= 12 ? "sha256:" + value : "sha256:" + value.slice(0, 8) + "…" + value.slice(-4);
}

function inferBotRole(botId: string, botName: string): CrewBotRole {
  const text = (botId + " " + botName).toLowerCase();
  if (text.includes("chief") || text.includes("architect")) return "architect";
  if (text.includes("review")) return "reviewer";
  if (text.includes("research")) return "researcher";
  if (text.includes("design")) return "designer";
  if (text.includes("test") || text.includes("qa")) return "tester";
  return "builder";
}

/** One deliverable row; a row without a safe relative path is dropped rather than guessed. */
export function deliverableRowOf(deliverable: SessionDeliverable, index: number): DeliverableRow | null {
  const path = safeRelativePath(deliverable.path ?? null);
  if (!path) return null;
  const rawState = typeof deliverable.state === "string" ? deliverable.state : "";
  const state = (rawState in STATE_COPY ? rawState : "unknown") as DeliverableStateKey;
  const copy = STATE_COPY[state];
  const taskId = safeText(deliverable.task_id ?? null, 120) ?? "";
  const attemptId = safeText(deliverable.attempt_id ?? null, 120) ?? "";
  const botId = safeText(deliverable.producing_bot_id ?? null, 120) ?? "unknown";
  const botName = safeText(deliverable.producing_bot_name ?? null, 120) ?? botId;
  const revision = safeText(deliverable.revision ?? null, 80) ?? "";
  const revisionShort = revision ? revision.slice(0, 7) : "";
  const digestRaw = safeText(deliverable.digest ?? null, 80) ?? "";
  const size = countOf(deliverable.size);
  const evidence = state === "verified" ? safeText(deliverable.evidence ?? null, 400) : null;
  const movedTo = safeRelativePath(deliverable.moved_to ?? null);
  const lastSeenClock = shortClock(deliverable.last_seen_at ?? null);
  const currentDigestShort = deliverable.current_digest ? digestShort(deliverable.current_digest) : null;
  const currentSize = countOf(deliverable.current_size);
  const selectedByRaw = safeText(deliverable.selected_by ?? null, 40) ?? "unknown";
  const selectedBy = selectedByRaw === "person" ? "person" : selectedByRaw === "chief" ? "chief" : selectedByRaw;
  const selectedByLabel = selectedBy === "person" ? "Selected by person" : selectedBy === "chief" ? "Presented by Chief" : "Selected by " + selectedBy;
  const selectedAtClock = shortClock(deliverable.selected_at ?? null);
  let detail: string;
  switch (state) {
    case "verified":
      detail = evidence ? "Verified by " + evidence + " for revision " + (revisionShort || "Unknown") + "." : "Verified · no evidence label was recorded for this revision.";
      break;
    case "presented":
      detail = "Digest matches at presentation; no positive verification for this revision yet.";
      break;
    case "changed":
      detail = "Changed since presentation" + (currentDigestShort ? " · current " + currentDigestShort : "") + (currentSize !== null ? " · " + currentSize.toLocaleString("en-US") + " bytes" : "") + ". The flag stays until a new verified pass.";
      break;
    case "missing":
      detail = "Missing · last seen " + (lastSeenClock ?? "Unknown") + ". The presented path no longer holds the file.";
      break;
    case "moved":
      detail = movedTo
        ? "Moved to " + movedTo + " · last seen " + (lastSeenClock ?? "Unknown") + ". The digest matches the new path."
        : "Moved · destination not reported · last seen " + (lastSeenClock ?? "Unknown") + ".";
      break;
    default:
      detail = "State not reported; no claim is made about this file.";
  }
  return {
    key: "deliverable:" + path + ":" + taskId + ":" + index,
    path,
    taskId,
    attemptId,
    botId,
    botName,
    botRole: inferBotRole(botId, botName),
    revision,
    revisionShort,
    digest: digestRaw,
    digestShort: digestShort(digestRaw),
    size,
    state,
    stateLabel: copy.label,
    tone: copy.tone,
    evidence,
    detail,
    selectedBy,
    selectedByLabel,
    selectedAtClock,
    lastSeenClock,
    movedTo,
  };
}

export function deliverableOutlineOf(deliverables: readonly SessionDeliverable[] | null | undefined): DeliverableOutline {
  if (!Array.isArray(deliverables)) return EMPTY_OUTLINE;
  const source: readonly SessionDeliverable[] = deliverables;
  const rows = source
    .map((deliverable, index) => deliverableRowOf(deliverable, index))
    .filter((row): row is DeliverableRow => row !== null);
  const count = (state: DeliverableStateKey) => rows.filter((row) => row.state === state).length;
  return {
    known: true,
    rows,
    verified: count("verified"),
    presented: count("presented"),
    changed: count("changed"),
    missing: count("missing"),
    moved: count("moved"),
  };
}

/** "5 · 1 verified · 1 presented · 1 changed · 1 missing · 1 moved" in the other section counts' shape. */
export function deliverableCountSummary(outline: DeliverableOutline): string {
  if (!outline.known) return "";
  const parts = [String(outline.rows.length)];
  if (outline.verified > 0) parts.push(outline.verified + " verified");
  if (outline.presented > 0) parts.push(outline.presented + " presented");
  if (outline.changed > 0) parts.push(outline.changed + " changed");
  if (outline.missing > 0) parts.push(outline.missing + " missing");
  if (outline.moved > 0) parts.push(outline.moved + " moved");
  return parts.join(" · ");
}

export interface ChangedFileRow {
  path: string;
  status: string;
  statusLabel: string;
  additions: number;
  deletions: number;
}

const FILE_STATUS_LABEL: Record<string, string> = {
  added: "Added",
  modified: "Modified",
  renamed: "Renamed",
  copied: "Copied",
  untracked: "New",
  deleted: "Deleted",
  typechange: "Type changed",
  unmerged: "Conflicted",
};

/**
 * Observed changed files for a task, from its attempts' thread diffs. Deleted paths are not
 * presentable (the file is gone); a path that is not a safe relative path is dropped.
 */
export function changedFileRowsOf(files: readonly FileDiff[]): ChangedFileRow[] {
  const byPath = new Map<string, ChangedFileRow>();
  for (const file of files) {
    const path = safeRelativePath(file.path ?? null);
    if (!path || file.status === "deleted") continue;
    const status = safeText(file.status ?? null, 40) ?? "unknown";
    if (byPath.has(path)) continue;
    byPath.set(path, {
      path,
      status,
      statusLabel: FILE_STATUS_LABEL[status] ?? "Changed",
      additions: Number.isFinite(file.additions) ? file.additions : 0,
      deletions: Number.isFinite(file.deletions) ? file.deletions : 0,
    });
  }
  return [...byPath.values()].sort((left, right) => left.path.localeCompare(right.path));
}

/**
 * Concrete file paths in a task's declared write scope. Globs (asterisk, question mark, brackets,
 * braces) are patterns, not files, and are not offered as presentable paths.
 */
export function presentableScopePaths(writeScope: readonly string[] | null | undefined): string[] {
  const out: string[] = [];
  for (const entry of writeScope ?? []) {
    const path = safeRelativePath(entry ?? null);
    if (!path || /[*?[\]{}]/.test(path) || out.includes(path)) continue;
    out.push(path);
  }
  return out;
}

/** The worker threads whose diff can show this task's observed changed files (latest attempts first, max 3). */
export function changedFileThreads(task: { attempts: readonly { worker_thread_id?: string | null }[] }): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const attempt of [...task.attempts].reverse()) {
    const id = attempt.worker_thread_id?.trim();
    if (!id || seen.has(id)) continue;
    seen.add(id);
    out.push(id);
    if (out.length >= 3) break;
  }
  return out;
}
