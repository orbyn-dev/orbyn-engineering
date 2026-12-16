import type { SessionWorker } from "../../../../generated/SessionWorker";
import { WORKER_GROUP_ORDER, type WorkerGroup } from "./sessionTypes";

const WORKER_GROUP_LABEL: Record<WorkerGroup, string> = {
  attention: "Attention",
  running: "Running",
  waiting: "Waiting",
  settled: "Settled",
};
const ROLE_LABEL: Record<string, string> = {
  builder: "Builder",
  reviewer: "Reviewer",
  designer: "Designer",
  tester: "Tester",
  researcher: "Researcher",
  architect: "Architect",
  custom: "Custom",
};
const PERMISSION_LABEL: Record<string, string> = {
  supervised: "Ask before changes",
  auto_edits: "Auto edits",
  auto: "Auto",
  full_access: "Full access",
  no_approvals: "No approvals",
};

export type CountValue = number | bigint | string | null | undefined;

/** Reads a count the service may send as a number, a bigint-typed value or a numeric string. */
export function toCount(value: CountValue): number | null {
  if (typeof value === "number") return Number.isFinite(value) ? value : null;
  if (typeof value === "bigint") return Number(value);
  if (typeof value === "string" && /^\d+$/.test(value.trim())) {
    const parsed = Number(value.trim());
    return Number.isSafeInteger(parsed) ? parsed : null;
  }
  return null;
}

export function formatCount(value: number): string {
  return Math.round(value).toLocaleString("en-US");
}

/** "10:41" on a 24-hour clock, independent of the person's timestamp preference. */
export function shortClock(iso: string | null | undefined): string | null {
  if (!iso) return null;
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return null;
  return new Intl.DateTimeFormat("en-GB", { hour: "2-digit", minute: "2-digit", hour12: false }).format(date);
}

/** "38 s", "12 min", "1 h 20 min" for a duration in milliseconds. */
export function formatElapsedMs(ms: number): string | null {
  if (!Number.isFinite(ms)) return null;
  const seconds = Math.max(0, Math.round(ms / 1000));
  if (seconds < 60) return `${seconds} s`;
  const minutes = Math.round(seconds / 60);
  if (minutes < 60) return `${minutes} min`;
  return `${Math.floor(minutes / 60)} h ${minutes % 60} min`;
}

/** A duration from a start instant to `now`, or null when the instant is missing or invalid. */
export function elapsedSince(iso: string | null | undefined, now: number): string | null {
  if (!iso) return null;
  const started = Date.parse(iso);
  if (Number.isNaN(started)) return null;
  return formatElapsedMs(Math.max(0, now - started));
}

export function workerGroupOf(group: string): WorkerGroup {
  return (WORKER_GROUP_ORDER as readonly string[]).includes(group) ? (group as WorkerGroup) : "settled";
}

export function roleLabelOf(role: string | null | undefined): string | null {
  return role ? ROLE_LABEL[role] ?? role : null;
}

export function permissionLabelOf(mode: string | null | undefined): string | null {
  return mode ? PERMISSION_LABEL[mode] ?? mode : null;
}

/** "U2 · Builder" when the name does not already name the role. */
export function workerNameOf(worker: Pick<SessionWorker, "bot_id" | "bot_name" | "role">): string {
  const base = worker.bot_name.trim() || worker.bot_id;
  const role = roleLabelOf(worker.role);
  if (!role || base.toLowerCase().includes(role.toLowerCase())) return base;
  return `${base} · ${role}`;
}

export function workerGroupLabel(group: WorkerGroup): string {
  return WORKER_GROUP_LABEL[group];
}
