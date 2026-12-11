import type { ActionKind, Approval, ApprovalState, JsonValue } from "../../api/types";
import type { DiffSummaryItem, PlanStep } from "./types";

function record(value: JsonValue | undefined): { [key in string]?: JsonValue } | null {
  if (value === undefined) return null;
  return typeof value === "object" && value !== null && !Array.isArray(value) ? value : null;
}

const ACTION_KINDS: readonly string[] = ["command", "file_change", "tool", "computer", "browser", "network"] satisfies ActionKind[];
const APPROVAL_STATES: readonly string[] = ["pending", "allowed", "denied", "expired"] satisfies ApprovalState[];

/** The Code Mode origin of an approval, read loosely: it is only drawn, never decided on. */
function viaFrom(value: unknown): Approval["via"] {
  if (typeof value !== "object" || value === null) return null;
  const { code_run: run, call, script_sha256: sha } = value as Record<string, unknown>;
  return typeof run === "string" && typeof call === "number" && typeof sha === "string"
    ? { code_run: run, call, script_sha256: sha }
    : null;
}

/** Reads an approval from an activity snapshot; null when it isn't one. */
export function approvalFromContent(
  content: JsonValue,
  threadId: string,
  runId: string | null,
  ts: string,
): Approval | null {
  const body = record(content);
  if (!body) return null;
  const id = body.id ?? body.approval_id;
  if (typeof id !== "string") return null;
  const str = (key: string) => {
    const value = body[key];
    return typeof value === "string" ? value : null;
  };
  const kind = str("kind");
  const state = str("state");
  return {
    id,
    thread_id: str("thread_id") ?? threadId,
    run_id: str("run_id") ?? runId ?? "",
    kind: kind && ACTION_KINDS.includes(kind) ? (kind as ActionKind) : "tool",
    summary: str("summary") ?? "Approval requested",
    detail: body.detail ?? null,
    state: state && APPROVAL_STATES.includes(state) ? (state as ApprovalState) : "pending",
    decided_by: str("decided_by"),
    decided_at: str("decided_at"),
    created_at: str("created_at") ?? ts,
    via: viaFrom(body.via),
  };
}

export function planSteps(content: JsonValue): PlanStep[] {
  const body = record(content);
  const raw = Array.isArray(content)
    ? content
    : (body?.steps ?? body?.entries ?? body?.items ?? null);
  if (!Array.isArray(raw)) return [];
  const steps: PlanStep[] = [];
  for (const entry of raw) {
    if (typeof entry === "string") {
      steps.push({ text: entry, status: null });
      continue;
    }
    const step = record(entry);
    if (!step) continue;
    const text = step.title ?? step.text ?? step.content ?? step.description;
    if (typeof text !== "string") continue;
    steps.push({ text, status: typeof step.status === "string" ? step.status : null });
  }
  return steps;
}

export function diffFiles(content: JsonValue): DiffSummaryItem["files"] {
  const body = record(content);
  const raw = Array.isArray(content) ? content : (body?.files ?? null);
  if (!Array.isArray(raw)) return [];
  const files: DiffSummaryItem["files"] = [];
  for (const entry of raw) {
    const file = record(entry);
    if (!file || typeof file.path !== "string") continue;
    files.push({
      path: file.path,
      additions: typeof file.additions === "number" ? file.additions : null,
      deletions: typeof file.deletions === "number" ? file.deletions : null,
    });
  }
  return files;
}

export function outcomeType(outcome: JsonValue | null): string | null {
  const body = outcome === null ? null : record(outcome);
  return typeof body?.type === "string" ? body.type : null;
}
