import { Inbox } from "lucide-react";
import { routeHref, type Route } from "../../../../product/state/route";
import { useRepo } from "../../autopilot/approvals/AutonomyAreas";
import { useNeedsYou, type NeedsState } from "../../needsyou/useNeedsYou";
import { useSharedNeeds } from "../../needsyou/NeedsYouShared";
import "./flow-live.css";
import { useCrewFlag } from "./useCrewFlag";

/** The count follows the same project and read as the decision it opens. */
export function CrewNavRow({ route }: { route: Route }) {
  const on = useCrewFlag();
  const shared = useSharedNeeds();
  if (!on) return null;
  return shared ? <InboxRow route={route} {...shared} /> : <Alone route={route} />;
}

function Alone({ route }: { route: Route }) {
  const repo = useRepo();
  const project = repo === "loading" || repo === null ? null : repo.id;
  const state = useNeedsYou(project);
  return <InboxRow route={route} project={project} state={state} />;
}

function InboxRow({ route, project, state }: { route: Route; project: string | null; state: NeedsState }) {
  const href = routeHref({ name: "crew", tab: "inbox", ...(project ? { repo: project } : {}) });
  return (
    <a className="nav-row" href={href} aria-current={route.name === "crew" && route.tab === "inbox" ? "page" : undefined}>
      <Inbox size={16} aria-hidden />
      <span className="nav-row-label">Inbox</span>
      <Count state={state} />
    </a>
  );
}

function Count({ state }: { state: NeedsState }) {
  const count = state.status === "ready" ? state.items.length : 0;
  if (count === 0) return null;
  return (
    <span className="fv-nav-count" aria-label={`${count} ${count === 1 ? "thing waits" : "things wait"} for you`}>
      {count}
    </span>
  );
}
