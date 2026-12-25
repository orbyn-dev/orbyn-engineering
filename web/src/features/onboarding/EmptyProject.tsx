import { useEffect } from "react";
import { redirect } from "../../product/state/route";
import { useWorkspace, useVisibleProjects } from "../../product/state/workspace";
import { ErrorState, Loading, MissingPage } from "../../product/ui/states";
import "./onboarding.css";

/** Legacy project links resolve into a draft or a trust request, without creating a thread. */
export function EmptyProject({ projectId }: { projectId: string }) {
  const projects = useVisibleProjects();
  const loaded = useWorkspace((state) => state.projects);
  const list = useWorkspace((state) => state.threadIds[projectId]);
  const refreshProjects = useWorkspace((state) => state.refreshProjects);
  const refreshThreads = useWorkspace((state) => state.refreshThreads);
  const project = projects?.find((entry) => entry.id === projectId);
  const passOn = project !== undefined && (!project.trusted || list?.data != null);
  useEffect(() => {
    if (passOn) redirect(project?.trusted ? { name: "new", projectId } : { name: "trust", projectId, threadId: null });
  }, [passOn, projectId, project?.trusted]);

  if (!projects) {
    return loaded.error ? (
      <div className="empty-project">
        <ErrorState title="Couldn't load this project" failure={loaded.error} onRetry={() => void refreshProjects()} />
      </div>
    ) : (
      <Loading label="Loading project" rows={3} />
    );
  }
  if (!project) return <MissingPage project />;
  if (!project.trusted) return null;
  if (list?.data == null) {
    return list?.error ? (
      <div className="empty-project">
        <ErrorState title="Couldn't load this project's threads" failure={list.error} onRetry={() => void refreshThreads(projectId)} />
      </div>
    ) : (
      <Loading label="Loading project" rows={3} />
    );
  }
  return null;
}
