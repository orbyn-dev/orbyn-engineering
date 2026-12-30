import { useEffect, type ReactNode } from "react";
import { Empty, ErrorState, Loading } from "../../../product/ui/states";
import { redirect } from "../../../product/state/route";
import { useVisibleProjects, useWorkspace } from "../../../product/state/workspace";
import { useCrewFlag } from "../../../product/state/connection";
import { Frame } from "../shared/Frame";
import type { Period } from "./contract";
import { Dashboard } from "./Dashboard";
import { text } from "./model";
import { ALL } from "./prefs";

const Card = ({ compact, children }: { compact?: boolean; children: ReactNode }) => (
  <Frame sheet={!compact} live>
    {children}
  </Frame>
);

/**
 * The Dashboard sub-view of the Crew Review tab (`#/crew/review/dashboard`, Crew Designs "23. Dashboard", which draws it inside that
 * tab), on the real reads. Nothing is drawn, and no Crew route is read, while the service's Crew Preview is off. The project list is
 * read here when the shell has not loaded it. `wanted` is the project the address named; it falls back to the one a person chose last, then the first listed.
 * Every control here is a read: choosing a project or a period reads again and sends nothing else.
 */
export function LiveDashboard({
  wanted,
  wantedDays,
  compact,
  hideProjectMenu = false,
  showProjectName = false,
  hideNeedsYou = true,
  onChoice,
  onResolved,
}: {
  wanted?: string;
  wantedDays?: Period;
  compact?: boolean;
  hideProjectMenu?: boolean;
  showProjectName?: boolean;
  hideNeedsYou?: boolean;
  onChoice?: (project: string, days: Period) => void;
  onResolved?: (project: string, days: Period) => void;
}) {
  const on = useCrewFlag();
  const projects = useVisibleProjects();
  const failure = useWorkspace((state) => state.projects.error);
  const refresh = useWorkspace((state) => state.refreshProjects);
  useEffect(() => {
    if (on) void refresh();
  }, [on, refresh]);
  if (!on) return null;
  if (projects === null) {
    return (
      <Card compact={compact}>
        {failure ? <ErrorState compact={compact} title="Can’t read the projects" failure={failure} onRetry={() => void refresh()} /> : <Loading label="Reading projects" rows={2} />}
      </Card>
    );
  }
  const repos = projects.filter((entry) => entry.is_git);
  if (repos.length === 0) return <Card compact={compact}><Empty title="No project to show" /></Card>;
  // Resolve project eligibility before mounting Dashboard so selecting a non-Git folder never falls back to another Git project.
  const requested = wanted && wanted !== ALL ? projects.find((entry) => entry.id === wanted) : undefined;
  if (requested && !requested.is_git) {
    const folderName = text(requested.name);
    return (
      <Card compact={compact}>
        <Empty title="Dashboard needs a Git repository">
          <p>{folderName ? `${folderName} is a plain folder, so there are no Git metrics to show.` : "Choose a Git project to view dashboard metrics."}</p>
        </Empty>
      </Card>
    );
  }
  return (
    <Card compact={compact}>
      {/* `Dashboard` syncs `wanted` and `wantedDays` without remounting, so choosing from the UI updates the address without losing focus or looping. */}
      <Dashboard
        key={repos.map((entry) => entry.id).join(",")}
        projects={repos}
        compact={compact}
        hideProjectMenu={hideProjectMenu}
        showProjectName={showProjectName}
        hideNeedsYou={hideNeedsYou}
        wanted={wanted}
        wantedDays={wantedDays}
        onChoice={onChoice ?? (compact ? undefined : (next, period) => redirect({ name: "crew", tab: "review", view: "dashboard", repo: next, days: period }))}
        onResolved={onResolved}
      />
    </Card>
  );
}
