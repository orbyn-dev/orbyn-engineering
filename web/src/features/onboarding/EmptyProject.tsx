import { useEffect } from "react";
import { redirect, routeHref } from "../../product/state/route";
import { useWorkspace, useVisibleProjects } from "../../product/state/workspace";
import { Empty, ErrorState, Loading } from "../../product/ui/states";
import { LinkButton } from "../../ui/controls";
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
      <div className="page page-centered">
        <ErrorState heading="h1" title="Couldn't load this project" failure={loaded.error} onRetry={() => void refreshProjects()} />
      </div>
    ) : (
      <Loading label="Loading project" rows={3} />
    );
  }
  if (!project) {
    return (
      <div className="page page-centered">
        <Empty heading="h1" title="Project not found">
          <p>It may have been removed.</p>
          <LinkButton href={routeHref({ name: "home" })}>Back to workspace</LinkButton>
        </Empty>
      </div>
    );
  }
  if (!project.trusted) return null;
  if (list?.data == null) {
    return list?.error ? (
      <div className="page page-centered">
        <ErrorState heading="h1" title="Couldn't load this project's threads" failure={list.error} onRetry={() => void refreshThreads(projectId)} />
      </div>
    ) : (
      <Loading label="Loading project" rows={3} />
    );
  }
  return null;
}
