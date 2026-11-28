import { Users } from "lucide-react";
import { routeHref, type Route } from "../../../../product/state/route";
import { useRepo } from "../../autopilot/approvals/AutonomyAreas";
import { useNeedsYou, type NeedsState } from "../../needsyou/useNeedsYou";
import { useSharedNeeds } from "../../needsyou/NeedsYouShared";
import "./flow-live.css";
import { useCrewFlag } from "./useCrewFlag";

/**
 * The Crew row of the left bar, after Pull requests (Engineer Designs, the explorer frames): the icon, "Crew" and the Preview
 * label. Drawn only while the service says Crew Preview is on (`crew_preview` in its info); it opens the Crew view on Flow. The list of crews under it is Planned in the design
 * and is not drawn.
 */
export function CrewNavRow({ route }: { route: Route }) {
  const on = useCrewFlag();
  if (!on) return null;
  return (
    <a className="nav-row" href={routeHref({ name: "crew", tab: "flow" })} aria-current={route.name === "crew" ? "page" : undefined}>
      <Users size={15} aria-hidden />
      <span className="nav-row-label">Crew</span>
      <span className="fv-nav-note">Preview</span>
      <NeedsCount />
    </a>
  );
}

/** What waits for the person: the Inbox's own read and number, in the muted ink, and nothing at zero or while it is not known. */
function NeedsCount() {
  const shared = useSharedNeeds();
  return shared ? <Count state={shared.state} /> : <Alone />;
}

function Alone() {
  const repo = useRepo();
  return <Count state={useNeedsYou(repo === "loading" || repo === null ? null : repo.id)} />;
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
