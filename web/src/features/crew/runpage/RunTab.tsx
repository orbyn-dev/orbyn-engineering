import { ApiFailure } from "../../../api/client";
import { useWaited } from "../../../lib/motion";
import { Empty, ErrorState } from "../../../product/ui/states";
import { useFlowTask } from "../flow/live/useFlow";
import { RunPage, type SavedRunSnapshot } from "./RunPage";
import { RunPageShape } from "./shape";

/** The Run page of a task by id: reads the task, then draws it. While it reads, the page's own shape is drawn past a
 * 400 ms wait (frame `runpage-loading`), never before, so a quick read shows the page and no skeleton. The wait is owned
 * here, so the page taking over from the tab's shape does not start a second one. When a saved snapshot is provided and
 * the live task is absent (`404` or empty id), renders the read-only snapshot without an error alert (`runpage-other-device`). */
export function RunTab({
  task,
  projectId = null,
  pull,
  currentHead = null,
  onBack,
  saved,
}: {
  task: string;
  projectId?: string | null;
  pull: number | null;
  currentHead?: string | null;
  onBack?(): void;
  saved?: SavedRunSnapshot;
}) {
  const hasId = task.trim() !== "";
  const read = useFlowTask(task, hasId);
  const slow = useWaited(true);
  if (!hasId) {
    return saved ? (
      <RunPage
        detail={saved.detail}
        projectId={projectId}
        savedRun={saved.run}
        savedArtifacts={saved.artifacts}
        fromSavedFile
        liveTaskAbsent
        pull={pull}
        currentHead={currentHead}
        onBack={onBack}
        slow={slow}
      />
    ) : (
      <Empty title="This run isn’t in Flow" />
    );
  }
  if (read.status === "loading") return <RunPageShape slow={slow} />;
  if (!read.data) {
    if (read.error instanceof ApiFailure && read.error.status === 404) {
      return saved ? (
        <RunPage
          detail={saved.detail}
          projectId={projectId}
          savedRun={saved.run}
          savedArtifacts={saved.artifacts}
          fromSavedFile
          liveTaskAbsent
          pull={pull}
          currentHead={currentHead}
          onBack={onBack}
          slow={slow}
        />
      ) : (
        <Empty title="This run isn’t in Flow" />
      );
    }
    return (
      <ErrorState
        title="Can’t read this run"
        failure={read.error}
        onRetry={() => void read.reload()}
      />
    );
  }
  return (
    <RunPage
      detail={read.data}
      projectId={projectId}
      pull={pull}
      currentHead={currentHead}
      onBack={onBack}
      slow={slow}
    />
  );
}
