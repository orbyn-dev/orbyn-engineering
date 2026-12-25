import { Inbox } from "lucide-react";
import { routeHref, type Route } from "../../../../product/state/route";
import { useNeedsYou, type NeedsState } from "../../needsyou/useNeedsYou";
import { useSharedNeeds } from "../../needsyou/NeedsYouShared";
import "./flow-live.css";
import { useCrewFlag } from "../../../../product/state/connection";

/** Sidebar Inbox opens the scope the person last chose there; project links live on the folder rows too. */
export function CrewNavRow({ route, compact = false }: { route: Route; compact?: boolean }) {
  const on = useCrewFlag();
  const shared = useSharedNeeds();
  if (!on) return null;
  return shared
    ? <InboxRow route={route} state={shared.state} project={shared.inboxProject} compact={compact} />
    : <Alone route={route} compact={compact} />;
}

function Alone({ route, compact }: { route: Route; compact: boolean }) {
  const project = route.name === "crew" && route.tab === "inbox" ? route.repo ?? null : null;
  const state = useNeedsYou(project);
  return <InboxRow route={route} state={state} project={project} compact={compact} />;
}

function countSummary(state: NeedsState): { count: number; hasError: boolean } {
  const hasError =
    state.status === "error" || (state.status === "ready" && state.partial.length > 0 && !state.items.length);
  const count =
    state.status === "ready"
      ? state.globalCount ?? state.items.filter((item) => item.kind !== "autonomy").length
      : 0;
  return { count, hasError };
}

function InboxRow({ route, state, project, compact }: { route: Route; state: NeedsState; project: string | null; compact: boolean }) {
  const href = routeHref({ name: "crew", tab: "inbox", ...(project ? { repo: project } : {}) });
  const { count, hasError } = countSummary(state);
  const label = hasError
    ? "Inbox, some requests could not be checked"
    : count > 0
      ? `Inbox, ${count} ${count === 1 ? "item needs" : "items need"} you`
      : "Inbox";
  const title = compact
    ? hasError
      ? "Inbox — some requests could not be checked"
      : count > 0
        ? `Inbox (${count})`
        : "Inbox"
    : undefined;
  return (
    <a
      className="nav-row"
      href={href}
      aria-label={label}
      title={title}
      aria-current={route.name === "crew" && route.tab === "inbox" ? "page" : undefined}
    >
      <Inbox size={16} aria-hidden />
      <span className="nav-row-label">Inbox</span>
      <Count count={count} hasError={hasError} />
    </a>
  );
}

function Count({ count, hasError }: { count: number; hasError: boolean }) {
  if (hasError) {
    return <span className="fv-nav-count" aria-label="Some requests could not be checked">!</span>;
  }
  if (count === 0) return null;
  return (
    <span className="fv-nav-count" aria-label={`${count} ${count === 1 ? "thing waits" : "things wait"} for you`}>
      {count}
    </span>
  );
}
