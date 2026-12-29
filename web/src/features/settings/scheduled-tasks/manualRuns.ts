import { useAsync } from "../../../lib/useAsync";
import { useTaskListRefresh } from "../../../product/tasks/taskActions";
import { listScheduledTasks } from "../api";

export function useTaskList() {
  const tasks = useAsync("tasks", (signal) => listScheduledTasks(signal));
  useTaskListRefresh(tasks.reload);
  return tasks;
}
