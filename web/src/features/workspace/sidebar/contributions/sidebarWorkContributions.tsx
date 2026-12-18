import { Clock, GitPullRequest, Puzzle, Users } from "lucide-react";
import { Fragment, useMemo, type ReactNode } from "react";
import { ContributionHost, orderContributions, resolveContributionSurfaceMode, validateContributionEntries, type ContributionEntry } from "../../../../product/contributions/registry";
import { routeHref, type Route } from "../../../../product/state/route";
import { useCrewFlag, useSharedNeeds } from "../../../crew";
import { IssuesNav } from "../../../issues";
import { PullsCount } from "../../../pulls";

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
          <WorkNavRow label="Crew" icon={<Users size={16} aria-hidden />} route={{ name: "crew", tab: "team", ...scope }} current={false} />
          {inCrew ? (
            <div className="sidebar-ws-list">
              <WorkNavRow label="Team" icon={null} route={{ name: "crew", tab: "team", ...scope }} current={route.name === "crew" && route.tab === "team"} />
              <WorkNavRow label="Activity" icon={null} route={{ name: "crew", tab: "activity", ...scope }} current={route.name === "gate" || (route.name === "crew" && route.tab === "activity")} />
            </div>
          ) : null}
        </>
      ),
    },
    { id: "work.reviews", order: 20, render: ({ route }) => <WorkNavRow label="Reviews" icon={<GitPullRequest size={16} aria-hidden />} route={{ name: "pulls" }} current={route.name === "pulls"} badge={<PullsCount />} /> },
    { id: "work.issues", order: 30, render: ({ route }) => <IssuesNav current={route.name === "issues"} /> },
    { id: "work.scheduled", order: 40, render: ({ route }) => <WorkNavRow label="Scheduled" icon={<Clock size={16} aria-hidden />} route={{ name: "tasks" }} current={route.name === "tasks"} /> },
    { id: "work.plugins", order: 50, render: ({ route }) => <WorkNavRow label="Plugins" icon={<Puzzle size={16} aria-hidden />} route={{ name: "plugins" }} current={route.name === "plugins"} /> },
  ]),
);

export function SidebarWorkLinks({ route, entries = SIDEBAR_WORK_CONTRIBUTIONS }: { route: Route; entries?: readonly ContributionEntry<SidebarWorkContributionProps>[] }) {
  const crew = useCrewFlag();
  const shared = useSharedNeeds();
  const repo = (route.name === "crew" ? route.repo : null) ?? shared?.project;
  const scope = useMemo(() => (repo ? { repo } : {}), [repo]);
  const inCrew = (route.name === "crew" && route.tab !== "inbox") || route.name === "gate";
  const props = useMemo<SidebarWorkContributionProps>(() => ({ route, crew, scope, inCrew }), [route, crew, scope, inCrew]);
  if (resolveContributionSurfaceMode() === "fallback") {
    return <>{SIDEBAR_WORK_CONTRIBUTIONS.map((e) => (!e.when || e.when(props) ? <Fragment key={e.id}>{e.render(props)}</Fragment> : null))}</>;
  }
  const ordered = entries === SIDEBAR_WORK_CONTRIBUTIONS ? entries : orderContributions(validateContributionEntries(entries));
  return <>{ordered.map((entry) => <ContributionHost key={entry.id} entry={entry} props={props} resetKey={props} />)}</>;
}
