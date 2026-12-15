import type { ScheduledTask } from "../../../api/types";
import { useWorkspace } from "../../../product/state/workspace";
import { cadence } from "./scheduleTime";

export function ScheduleScope({ threadId, projectId }: { threadId?: string | null; projectId: string }) {
  const thread = useWorkspace((state) => threadId ? state.threads[threadId] : undefined);
  const current = thread?.project_id === projectId ? thread : undefined;
  const permission = current?.lifecycle?.permission_mode;
  return (
    <div className="schedule-scope">
      <span>Run in</span>
      <b>{threadId ? current?.title || "Existing thread" : "New thread each run"}</b>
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
