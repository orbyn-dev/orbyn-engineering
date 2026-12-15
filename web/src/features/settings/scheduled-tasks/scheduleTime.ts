import type { ScheduledTask } from "../../../api/types";
import { scheduleLabel } from "../../../product/tasks/taskSchedule";

export function offsetLabel(minutes: number): string {
  const absolute = Math.abs(minutes);
  return `UTC${minutes < 0 ? "−" : "+"}${String(Math.floor(absolute / 60)).padStart(2, "0")}:${String(absolute % 60).padStart(2, "0")}`;
}

export function cadence(schedule: ScheduledTask["schedule"]): string {
  const label = scheduleLabel(schedule);
  return schedule.kind === "fixed_time" ? `${label} · ${offsetLabel(schedule.utc_offset_minutes)}` : label;
}

/** Display the service's next instant in the fixed schedule's offset. Only
 * intervals use the viewer's offset at the future instant, including DST. */
export function nextFiring(task: ScheduledTask): string {
  if (!task.enabled) return "Paused";
  if (task.schedule.kind === "webhook") return "When a webhook arrives";
  if (task.schedule.kind === "after_thread") return "Waiting for the linked thread";
  const instant = new Date(task.next_run_at ?? "");
  if (!Number.isFinite(instant.getTime())) return "Not reported";
  const offset = task.schedule.kind === "fixed_time" ? task.schedule.utc_offset_minutes : -instant.getTimezoneOffset();
  const local = new Date(instant.getTime() + offset * 60_000);
  return `${local.toISOString().slice(0, 16).replace("T", " ")} ${offsetLabel(offset)}`;
}
