import { useEffect, useState, type ReactNode } from "react";
import { Empty, ErrorState, Loading } from "../../../../product/ui/states";
import { useVisibleProjects, useWorkspace } from "../../../../product/state/workspace";
import { useCrewPreview } from "../../autopilot/approvals/useCrew";
import { Frame } from "../../shared/Frame";
import { LiveOracleReport } from "./LiveOracleReport";
import { LiveOracleSettings } from "./LiveOracleSettings";

function Card({ children }: { children: ReactNode }) {
  return <Frame sheet live>{children}</Frame>;
}

/**
 * Live Independent oracle entry component for Settings › Crew (`#/settings/crew/oracle` and `#/settings/crew/oracle/report`).
 * Nothing is drawn or read while Crew Preview is off.
 */
export function LiveOracle({ view, initial }: { view: "settings" | "report"; initial?: string }) {
  const on = useCrewPreview();
  const projects = useVisibleProjects();
  const failure = useWorkspace((state) => state.projects.error);
  const refresh = useWorkspace((state) => state.refreshProjects);
  const [chosen, setChosen] = useState<string | null>(initial ?? null);

  useEffect(() => {
    if (on) void refresh();
  }, [on, refresh]);

  if (!on) return null;
  if (projects === null) {
    return (
      <Card>
        {failure ? (
          <ErrorState title="Can’t read the projects" failure={failure} onRetry={() => void refresh()} />
        ) : (
          <Loading label="Reading projects" rows={2} />
        )}
      </Card>
    );
  }
  const project = projects.find((entry) => entry.id === chosen) ?? projects[0];
  if (!project) return <Card><Empty title="No project to show" /></Card>;

  return view === "settings" ? (
    <LiveOracleSettings key={project.id} project={project.id} name={project.name} projects={projects} onPick={setChosen} />
  ) : (
    <LiveOracleReport key={project.id} project={project.id} name={project.name} projects={projects} onPick={setChosen} />
  );
}
