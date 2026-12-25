import type { SessionJob } from "../../../../generated/SessionJob";
import type { SessionTask } from "../../../../generated/SessionTask";
import type { SessionWorker } from "../../../../generated/SessionWorker";

export const makeSessionWorker = (
  over: Partial<SessionWorker> & Pick<SessionWorker, "bot_id" | "bot_name">,
): SessionWorker => ({
  group: "settled",
  status_label: "Idle",
  queue_depth: 0,
  source: "goal",
  ...over,
});

export const makeSessionTask = (
  over: Partial<SessionTask> & Pick<SessionTask, "id" | "title">,
): SessionTask => ({
  kind: "work",
  state: "pending",
  depends_on: [],
  blocked_by: [],
  verification: "not_required",
  attempts: [],
  ...over,
});

export const secs = (n: number) => n as unknown as bigint;

export const makeSessionJob = (
  defaultStartedAt: string,
  over: Partial<SessionJob> & Pick<SessionJob, "task_id" | "title">,
): SessionJob => ({
  kind: "shell",
  state: "finished",
  started_at: defaultStartedAt,
  elapsed_secs: secs(38),
  stoppable: false,
  ...over,
});
