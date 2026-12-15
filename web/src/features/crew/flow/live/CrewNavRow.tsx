import { Inbox } from "lucide-react";
import { routeHref, type Route } from "../../../../product/state/route";
import { useNeedsYou, type NeedsState } from "../../needsyou/useNeedsYou";
import { useSharedNeeds } from "../../needsyou/NeedsYouShared";
import "./flow-live.css";
import { useCrewFlag } from "./useCrewFlag";

/** The count follows the same project and read as the decision it opens. */
export function CrewNavRow({ route }: { route: Route }) {
  const on = useCrewFlag();
  const shared = useSharedNeeds();
  if (!on) return null;
  return shared ? <InboxRow route={route} state={shared.state} project={shared.inboxProject} /> : <Alone route={route} />;
}

function Alone({ route }: { route: Route }) {
  const project = route.name === "crew" && route.tab === "inbox" ? route.repo ?? null : null;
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
  if (state.status === "error" || (state.status === "ready" && state.partial.length && !state.items.length)) {
    return <span className="fv-nav-count" aria-label="Some requests could not be checked">!</span>;
  }
  const count = state.status === "ready" ? state.items.filter((item) => item.kind !== "autonomy").length : 0;
  if (count === 0) return null;
  return (
    <span className="fv-nav-count" aria-label={`${count} ${count === 1 ? "thing waits" : "things wait"} for you`}>
      {count}
    </span>
  );
}
