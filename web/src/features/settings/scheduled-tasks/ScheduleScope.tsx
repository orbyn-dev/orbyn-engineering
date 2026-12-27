import { CheckCircle2, GitBranch } from "lucide-react";
import type { Project, ScheduledTask } from "../../../api/types";
import type { TaskRunDestination } from "../../../generated/TaskRunDestination";
import { ACCESS } from "../../../product/composer/access";
import { useWorkspace } from "../../../product/state/workspace";
import { cadence } from "./scheduleTime";

/** Compact checkout and thread-access summary shown on each task row before enabling. */
export function TaskRowScope({ task, project }: { task: ScheduledTask; project?: Project }) {
  const thread = useWorkspace((state) => (task.thread_id ? state.threads[task.thread_id] : undefined));
  const current = thread?.project_id === task.project_id ? thread : undefined;
  const checkout = current?.worktree
    ? current.worktree.branch
    : current?.cwd
      ? current.cwd
      : task.thread_id
        ? current?.title || "Existing thread"
        : "Current checkout";
  const mode = current?.lifecycle?.permission_mode ?? task.permission_mode;
  const access = mode
    ? (mode in ACCESS ? ACCESS[mode].shortLabel : mode.replaceAll("_", " "))
    : task.thread_id ? "Thread access not reported" : "Project default access";
  const parts = [project?.name, checkout, access].filter((entry): entry is string => Boolean(entry));
  const fullPath = current?.worktree?.path ?? current?.cwd ?? project?.path;
  const title = fullPath ? `${parts.join(" · ")} (${fullPath})` : parts.join(" · ");
  return <small className="task-scope-line" title={title}>{parts.join(" · ")}</small>;
}

export function ScheduleScope({ threadId, projectId }: { threadId?: string | null; projectId: string }) {
  const thread = useWorkspace((state) => threadId ? state.threads[threadId] : undefined);
  const current = thread?.project_id === projectId ? thread : undefined;
  const permission = current?.lifecycle?.permission_mode;
  const checkout = current?.worktree
    ? `${current.worktree.branch} · ${current.worktree.path}`
    : current?.cwd;
  return (
    <div className="schedule-scope">
      <span>Run in</span>
      <b>{threadId ? current?.title || "Existing thread" : "New thread each run"}</b>
      {checkout ? (
        <>
          <span>Checkout</span>
          <code className="task-scope-checkout">{checkout}</code>
        </>
      ) : null}
      <span>Thread access</span>
      <b>{permission ? permission.replaceAll("_", " ") : "Not reported"}</b>
    </div>
  );
}

export function ScheduleList({ tasks, selected, onPick }: {
  tasks: ScheduledTask[];
  selected: string;
  onPick(id: string): void;
}) {
  return (
    <nav aria-label="Scheduled tasks" className="schedule-list">
      <div className="schedule-list-head">Scheduled tasks</div>
      {tasks.map((task) => (
        <button type="button" key={task.id} aria-current={task.id === selected ? "page" : undefined}
          onClick={() => onPick(task.id)}>
          <b>{task.name}</b>
          <span>{task.enabled ? cadence(task.schedule) : "Paused"}</span>
        </button>
      ))}
    </nav>
  );
}

/** Verified checkout & branch badge recorded on a TaskRun at admission, or a legacy indicator when absent. */
export function RunDestination({
  destination,
  projectName,
}: {
  destination?: TaskRunDestination;
  projectName?: string;
}) {
  if (!destination) {
    return (
      <div className="task-run-dest" data-destination-verified="false">
        <span
          className="task-run-dest-badge"
          data-verified="false"
          aria-label="Destination verification: Not recorded"
          title="Legacy run or firing that did not reach prompt admission"
        >
          Not recorded
        </span>
      </div>
    );
  }
  const label = destination.branch
    ? `Verified · ${projectName ? `${projectName} · ` : ""}${destination.branch}`
    : `Verified · ${projectName || "Checkout"}`;
  return (
    <div className="task-run-dest" data-destination-verified="true">
      <span className="task-run-dest-badge" data-verified="true">
        {destination.branch ? (
          <GitBranch size={11} strokeWidth={1.75} aria-hidden />
        ) : (
          <CheckCircle2 size={11} strokeWidth={1.75} aria-hidden />
        )}
        <span>{label}</span>
      </span>
      <span className="task-run-dest-path" title={destination.cwd}>
        {destination.cwd}
      </span>
    </div>
  );
}
