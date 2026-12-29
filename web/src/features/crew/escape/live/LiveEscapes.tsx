import { useEffect, useRef, useState, type ReactNode } from "react";
import { Empty, ErrorState, Loading } from "../../../../product/ui/states";
import { useVisibleProjects, useWorkspace } from "../../../../product/state/workspace";
import { useCrewFlag } from "../../../../product/state/connection";
import { Frame } from "../../shared/Frame";
import { LiveEscapeDashboard } from "./LiveEscapeDashboard";
import { LiveEscapeDetail } from "./LiveEscapeDetail";
import { LiveEscapeLog } from "./LiveEscapeLog";
import { LiveEscapePossible } from "./LiveEscapePossible";
import { clearEscapeReturn, readEscapeReturn } from "./useEscapes";

/** The page card these screens draw in, so a state before a project is known is not flush to the corner. */
function Card({ children }: { children: ReactNode }) {
  return <Frame sheet live>{children}</Frame>;
}

/**
 * The escape log screens on the real routes, opened by hash in a Preview build. Nothing is drawn, and no escape route is
 * read, while the service's Crew Preview is off. A Preview hash opens before the app shell loads the workspace, so the
 * log and the possible list read the project list themselves; one project is shown at a time, the first one listed until
 * a person chooses another from the page's project chip. The detail names its escape in the hash (`?id=`), so it needs
 * no project of its own: the escape says which project it belongs to. The log also draws narrow: below 640 px it measures its own width
 * (`escape-narrow-window`: two tiles and a card per escape), and `panel` is the 320 px side panel (`escape-narrow-panel`,
 * one counts card, a card per escape and an Open in Crew button that only navigates). `initial` is the project the address names (the
 * links of the log and the coverage map carry it), falling back to the first one listed when it is not visible.
 */
export function LiveEscapes({ view, id, panel = false, initial }: { view: "log" | "possible" | "dashboard" | "detail"; id?: string; panel?: boolean; initial?: string }) {
  const on = useCrewFlag();
  const projects = useVisibleProjects();
  const failure = useWorkspace((state) => state.projects.error);
  const refresh = useWorkspace((state) => state.refreshProjects);
  const [chosen, setChosen] = useState<string | null>(() => {
    if ((view === "log" || view === "possible") && !panel) {
      const back = readEscapeReturn(view);
      if (back) return back.project;
    }
    return initial ?? null;
  });
  const prevListRef = useRef<{ view: "log" | "possible" | "dashboard"; initial?: string } | null>(null);
  useEffect(() => {
    if (view === "detail") return;
    const prev = prevListRef.current;
    prevListRef.current = { view, initial };
    if (!prev) return;
    const back = (view === "log" || view === "possible") && !panel ? readEscapeReturn(view) : null;
    if (back) setChosen(back.project);
    else if (prev.initial !== initial || (view === "log" && initial === undefined)) setChosen(initial ?? null);
  }, [view, initial, panel]);
  useEffect(() => {
    if (on) void refresh();
  }, [on, refresh]);
  if (!on) return null;
  if (projects === null)
    return <Card>{failure ? <ErrorState title="Can’t read the projects" failure={failure} onRetry={() => void refresh()} /> : <Loading label="Reading projects" rows={2} />}</Card>;
  const project = projects.find((entry) => entry.id === chosen) ?? projects[0];
  if (!project) return <Card><Empty title="No project to show" /></Card>;
  const pickProject = (next: string) => {
    clearEscapeReturn();
    setChosen(next);
  };
  if (view === "log") return <LiveEscapeLog key={project.id} project={project.id} name={project.name} projects={projects} onPick={pickProject} panel={panel} />;
  if (view === "possible") return <LiveEscapePossible key={project.id} project={project.id} name={project.name} projects={projects} onPick={pickProject} panel={panel} />;
  if (view === "dashboard") return <LiveEscapeDashboard key={project.id} project={project.id} name={project.name} projects={projects} onPick={pickProject} />;
  return <LiveEscapeDetail id={id ?? ""} />;
}
