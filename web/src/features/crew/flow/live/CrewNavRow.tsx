import { Inbox } from "lucide-react";
import { routeHref, type Route } from "../../../../product/state/route";
import { useNeedsYou, type NeedsState } from "../../needsyou/useNeedsYou";
import { useSharedNeeds } from "../../needsyou/NeedsYouShared";
import "./flow-live.css";
import { useCrewFlag } from "./useCrewFlag";

/** Sidebar Inbox always opens all projects. Project links live on the folder rows. */
export function CrewNavRow({ route, compact = false }: { route: Route; compact?: boolean }) {
  const on = useCrewFlag();
  const shared = useSharedNeeds();
  if (!on) return null;
  return shared
    ? <InboxRow route={route} state={shared.state} compact={compact} />
    : <Alone route={route} compact={compact} />;
}

function Alone({ route, compact }: { route: Route; compact: boolean }) {
  const state = useNeedsYou(null);
  return <InboxRow route={route} state={state} compact={compact} />;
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

function InboxRow({ route, state, compact }: { route: Route; state: NeedsState; compact: boolean }) {
  const href = routeHref({ name: "crew", tab: "inbox" });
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
