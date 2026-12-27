import { useEffect, type ReactNode } from "react";
import { Empty, ErrorState, Loading } from "../../../product/ui/states";
import { useVisibleProjects, useWorkspace } from "../../../product/state/workspace";
import { useCrewFlag } from "../../../product/state/connection";
import { Frame } from "../shared/Frame";
import { validLessonId } from "./api";
import { LessonCard } from "./LessonCard";
import { BackToLessons } from "./LessonParts";

/**
 * Shared Crew-flag + visible-project gate for lesson detail and add pages: draws nothing while
 * Crew Preview is off or the named repository is not visible, and renders loading/error/empty
 * states before handing the resolved project to `render`.
 */
export function LessonProjectGate({
  repo,
  ready = true,
  render,
}: {
  repo?: string;
  ready?: boolean;
  render(project: { id: string; name: string }): ReactNode;
}) {
  const on = useCrewFlag();
  const projects = useVisibleProjects();
  const failure = useWorkspace((state) => state.projects.error);
  const refresh = useWorkspace((state) => state.refreshProjects);
  useEffect(() => {
    if (on) void refresh();
  }, [on, refresh]);
  if (!on || !ready) return null;
  if (projects === null)
    return (
      <Frame sheet live>
        {failure ? (
          <>
            <BackToLessons repo={repo ?? ""} />
            <ErrorState title="Can’t read the projects" failure={failure} onRetry={() => void refresh()} />
          </>
        ) : <Loading label="Reading projects" rows={2} />}
      </Frame>
    );
  // A named repository must be one the person sees; only an address that names none falls back to the first project.
  const named = repo !== undefined && repo !== "";
  const project = named ? projects.find((entry) => entry.id === repo) : projects[0];
  if (!project) return named ? null : <Frame sheet live><Empty title="No project to show" /></Frame>;
  return <>{render(project)}</>;
}

/**
 * One lesson's card on the real route, opened from a row of the list (Settings › Crew › Lessons). Nothing is drawn, and no
 * lesson route is read, while the service's Crew Preview is off or the route names a repository the project list does not
 * show: the contract answers 404 for an unknown repository, so a stale link draws nothing rather than silently opening
 * another repository's lessons. When the route names no lesson or an id the service rejects, no lesson route is read and
 * `<Empty title="Lesson unavailable">` is rendered with a return link to Lessons. The page reads the project list itself,
 * because a Preview hash can open before the app shell loads the workspace; the card's own read then answers 404 not_found
 * from a service without the lessons routes, and the card draws nothing at all.
 */
export function LessonCardPage({ id, repo }: { id?: string; repo?: string }) {
  const on = useCrewFlag();
  if (!on) return null;
  if (!id || !validLessonId(id)) {
    return (
      <Frame sheet live>
        <div className="cx-cwsheet">
          <BackToLessons repo={repo} />
          <Empty title="Lesson unavailable">
            <p>This link is missing a valid lesson ID. Return to Crew lessons to open a lesson.</p>
          </Empty>
        </div>
      </Frame>
    );
  }
  return (
    <LessonProjectGate
      repo={repo}
      render={(project) => <LessonCard key={`${project.id}:${id}`} id={id} repo={project.id} name={project.name} />}
    />
  );
}
