// @vitest-environment node
import { expect, it } from "vitest";
import type { ScheduledTask } from "../../api/types";
import { scheduleLabel, taskStatus } from "./taskSchedule";

const task = (over: Partial<ScheduledTask> = {}): ScheduledTask => ({
  id: "task-1",
  project_id: "p-app",
  thread_id: "t-approval",
  name: "Daily review",
  prompt: "Review the open changes.",
  engine: "claude",
  schedule: {
    kind: "interval",
    every_minutes: 60,
    time: null,
    weekdays: [],
    utc_offset_minutes: 0,
    only_on_success: false,
  },
  enabled: true,
  signature: null,
  has_secret: false,
  filters: [],
  dedupe: null,
  max_age_seconds: null,
  timestamp_path: null,
  next_run_at: null,
  last_run_at: null,
  last_status: "never",
  created_at: "",
  ...over,
});

it("names each schedule kind in words", () => {
  expect(scheduleLabel(task().schedule)).toBe("Every 60 min");
  expect(scheduleLabel({ ...task().schedule, kind: "fixed_time", time: "09:00", weekdays: [] })).toBe("Daily at 09:00");
  expect(scheduleLabel({ ...task().schedule, kind: "fixed_time", time: "09:00", weekdays: [1, 2, 3, 4, 5] })).toBe("Weekdays at 09:00");
  expect(scheduleLabel({ ...task().schedule, kind: "fixed_time", time: "09:00", weekdays: [1, 3] })).toBe("Mon, Wed at 09:00");
  expect(scheduleLabel({ ...task().schedule, kind: "webhook" })).toBe("On webhook");
  expect(scheduleLabel({ ...task().schedule, kind: "after_thread", only_on_success: false })).toBe("After a thread");
  expect(scheduleLabel({ ...task().schedule, kind: "after_thread", only_on_success: true })).toBe("After a thread succeeds");
});

it("maps the stored status to the row tone", () => {
  expect(taskStatus({ last_status: "never" }).tone).toBe("idle");
  expect(taskStatus({ last_status: "started" }).tone).toBe("ok");
  expect(taskStatus({ last_status: "The engine exited with status 1." }).tone).toBe("fail");
});

it("keeps the last check outcome consistent in Settings and thread automations", () => {
  expect(taskStatus({ last_status: "cancelled: Task was paused before starting." })).toEqual({
    tone: "neutral", text: "Cancelled · Task was paused before starting.",
  });
  expect(taskStatus({ last_status: "skipped_prerequisite: Branch unchanged." })).toEqual({
    tone: "neutral", text: "Skipped · Branch unchanged.",
  });
  expect(taskStatus({ last_status: "prerequisite_error: Git failed: /private/repo" })).toEqual({
    tone: "fail", text: "Check failed · Check the branch and checkout access.",
  });
});
