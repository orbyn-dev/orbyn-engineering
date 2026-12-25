import { BarChart3, BookOpen, Brain, Clock, GitPullRequest, Puzzle, ShieldAlert, Users } from "lucide-react";
import { Suspense, lazy, useMemo, type ReactNode } from "react";
import { create } from "zustand";
import { ContributionHost, orderContributions, validateContributionEntries, type ContributionEntry } from "../../../../product/contributions/registry";
import { useConnection } from "../../../../product/state/connection";
import { routeHref, type Route } from "../../../../product/state/route";

const LazyPullsCount = lazy(() => import("../../../pulls").then((module) => ({ default: module.PullsCount })));
const LazyIssuesNav = lazy(() => import("../../../issues").then((module) => ({ default: module.IssuesNav })));

const useSharedCrewProject = create<string | null>(() => null);
export const setSharedCrewProject = (project: string | null) => useSharedCrewProject.setState(project, true);

export interface SidebarWorkContributionProps {
  route: Route;
  crew: boolean;
  inCrew: boolean;
  scope: { repo?: string };
}

function WorkNavRow({ label, icon, route, current, badge }: { label: string; icon: ReactNode; route: Route; current: boolean; badge?: ReactNode }) {
  return (
    <a className="nav-row" href={routeHref(route)} aria-current={current ? "page" : undefined}>
      {icon}
      <span className="nav-row-label">{label}</span>
      {badge ?? null}
    </a>
  );
}

export const SIDEBAR_WORK_CONTRIBUTIONS: readonly ContributionEntry<SidebarWorkContributionProps>[] = orderContributions(
  validateContributionEntries<ContributionEntry<SidebarWorkContributionProps>>([
    {
      id: "work.crew",
      order: 10,
      when: ({ crew }) => crew,
      render: ({ route, inCrew, scope }) => (
        <>
          <WorkNavRow label="Crew" icon={<Users size={16} aria-hidden />} route={{ name: "crew", tab: "team", ...scope }} current={route.name === "crew" && route.tab === "setup"} />
          {inCrew ? (
            <div className="sidebar-ws-list">
              <WorkNavRow label="Team" icon={null} route={{ name: "crew", tab: "team", ...scope }} current={route.name === "crew" && route.tab === "team"} />
              <WorkNavRow label="Activity" icon={null} route={{ name: "crew", tab: "activity", ...scope }} current={route.name === "gate" || (route.name === "crew" && route.tab === "activity")} />
            </div>
          ) : null}
        </>
      ),
    },
    {
      id: "work.reviews",
      order: 20,
      render: ({ route }) => (
        <WorkNavRow
          label="Reviews"
          icon={<GitPullRequest size={16} aria-hidden />}
          route={{ name: "pulls" }}
          current={route.name === "pulls"}
          badge={<Suspense fallback={null}><LazyPullsCount /></Suspense>}
        />
      ),
    },
    {
      id: "work.issues",
      order: 30,
      render: ({ route }) => (
        <Suspense fallback={null}>
          <LazyIssuesNav current={route.name === "issues"} />
        </Suspense>
      ),
    },
    { id: "work.scheduled", order: 40, render: ({ route }) => <WorkNavRow label="Scheduled" icon={<Clock size={16} aria-hidden />} route={{ name: "tasks" }} current={route.name === "tasks"} /> },
    { id: "work.plugins", order: 50, render: ({ route }) => <WorkNavRow label="Plugins" icon={<Puzzle size={16} aria-hidden />} route={{ name: "plugins" }} current={route.name === "plugins"} /> },
    { id: "work.usage", order: 60, render: ({ route }) => <WorkNavRow label="Usage" icon={<BarChart3 size={16} aria-hidden />} route={{ name: "usage" }} current={route.name === "usage"} /> },
    { id: "work.skills", order: 70, render: ({ route }) => <WorkNavRow label="Skills" icon={<BookOpen size={16} aria-hidden />} route={{ name: "skills" }} current={route.name === "skills"} /> },
    { id: "work.memory", order: 80, render: ({ route }) => <WorkNavRow label="Memory" icon={<Brain size={16} aria-hidden />} route={{ name: "memory" }} current={route.name === "memory"} /> },
    { id: "work.security-review", order: 90, render: ({ route }) => <WorkNavRow label="Security review" icon={<ShieldAlert size={16} aria-hidden />} route={{ name: "security-review" }} current={route.name === "security-review"} /> },
  ]),
);

export const SIDEBAR_TOOL_ROUTE_NAMES = [
  "pulls",
  "issues",
  "tasks",
  "plugins",
  "usage",
  "skills",
  "memory",
  "security-review",
] as const;

export function SidebarCrewLink({ route }: { route: Route }) {
  const crew = useConnection((state) => state.crewPreview);
  const sharedProject = useSharedCrewProject();
  const repo = (route.name === "crew" ? route.repo : null) ?? sharedProject;
  const scope = useMemo(() => (repo ? { repo } : {}), [repo]);
  const inCrew = (route.name === "crew" && route.tab !== "inbox") || route.name === "gate";
  if (!crew) return null;
  return (
    <>
      <a
        className="nav-row"
        data-hub="crew"
        aria-current={route.name === "crew" && route.tab === "setup" ? "page" : undefined}
        href={routeHref({ name: "crew", tab: "team", ...scope })}
      >
        <Users size={16} aria-hidden />
        <span className="nav-row-label">Crew</span>
      </a>
      {inCrew ? (
        <div className="sidebar-ws-list">
          <WorkNavRow label="Team" icon={null} route={{ name: "crew", tab: "team", ...scope }} current={route.name === "crew" && route.tab === "team"} />
          <WorkNavRow label="Activity" icon={null} route={{ name: "crew", tab: "activity", ...scope }} current={route.name === "gate" || (route.name === "crew" && route.tab === "activity")} />
        </div>
      ) : null}
    </>
  );
}

export function SidebarWorkLinks({
  route,
  entries = SIDEBAR_WORK_CONTRIBUTIONS,
  toolsOnly = false,
}: {
  route: Route;
  entries?: readonly ContributionEntry<SidebarWorkContributionProps>[];
  toolsOnly?: boolean;
}) {
  const crew = useConnection((state) => state.crewPreview);
  const sharedProject = useSharedCrewProject();
  const repo = (route.name === "crew" ? route.repo : null) ?? sharedProject;
  const scope = useMemo(() => (repo ? { repo } : {}), [repo]);
  const inCrew = (route.name === "crew" && route.tab !== "inbox") || route.name === "gate";
  const props = useMemo<SidebarWorkContributionProps>(() => ({ route, crew, scope, inCrew }), [route, crew, scope, inCrew]);
  const ordered = entries === SIDEBAR_WORK_CONTRIBUTIONS ? entries : orderContributions(validateContributionEntries(entries));
  const visible = toolsOnly ? ordered.filter((entry) => entry.id !== "work.crew") : ordered;
  return <>{visible.map((entry) => <ContributionHost key={entry.id} entry={entry} props={props} resetKey={props} />)}</>;
}
