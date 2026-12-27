import type { ScheduledTask } from "../../api/types";

export const WEEKDAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/** "Daily at 09:00", "Every 30 min": what a task does, without its state. */
export function scheduleLabel(schedule: ScheduledTask["schedule"]): string {
  switch (schedule.kind) {
    case "interval": {
      const minutes = schedule.every_minutes;
      if (minutes === null) return "On an interval";
      return `Every ${minutes} min`;
    }
    case "fixed_time": {
      const time = schedule.time ?? "";
      const weekdays = schedule.weekdays ?? [];
      const days =
        weekdays.length === 0
          ? "Daily"
          : weekdays.length === 5 && weekdays.every((day) => day >= 1 && day <= 5)
            ? "Weekdays"
            : weekdays.map((day) => WEEKDAYS[day]).filter(Boolean).join(", ");
      return time ? `${days} at ${time}` : days;
    }
    case "webhook":
      return "On webhook";
    case "after_thread":
      return schedule.only_on_success ? "After a thread succeeds" : "After a thread";
    default:
      return schedule.kind;
  }
}

export function offsetLabel(minutes: number): string {
  const absolute = Math.abs(minutes);
  return `UTC${minutes < 0 ? "−" : "+"}${String(Math.floor(absolute / 60)).padStart(2, "0")}:${String(absolute % 60).padStart(2, "0")}`;
}

export function cadence(schedule: ScheduledTask["schedule"]): string {
  const label = scheduleLabel(schedule);
  return schedule.kind === "fixed_time" ? `${label} · ${offsetLabel(schedule.utc_offset_minutes)}` : label;
}

/** A prerequisite error can include raw Git stderr or a local path. Show the actionable cause only. */
function checkFailure(reason: string) {
  if (reason.startsWith("Prerequisite check timed out")) return "The branch check timed out.";
  if (reason.includes("was not found in the checkout")) return "The branch was not found in this checkout.";
  if (reason.includes("detached HEAD")) return "Choose a checkout on a branch.";
  return "Check the branch and checkout access.";
}

export function taskCheck(outcome: string, reason: string | null) {
  switch (outcome) {
    case "prerequisite_error":
      return { label: "Check failed", reason: checkFailure(reason ?? ""), failed: true };
    case "skipped_prerequisite":
    case "skipped":
      return { label: "Skipped", reason, failed: false };
    case "cancelled":
      return { label: "Cancelled", reason, failed: false };
    default:
      return null;
  }
}

/** The list and thread receive the same outcome and reason joined in last_status. */
export function taskStatus({ last_status: status }: Pick<ScheduledTask, "last_status">) {
  if (status === "never" || status === "started") return { tone: status === "never" ? "idle" : "ok", text: null };
  const split = status.indexOf(": ");
  const check = taskCheck(split < 0 ? status : status.slice(0, split), split < 0 ? null : status.slice(split + 2));
  if (!check) return { tone: "fail", text: `Failed · ${status}` };
  return { tone: check.failed ? "fail" : "neutral", text: [check.label, check.reason].filter(Boolean).join(" · ") };
}
