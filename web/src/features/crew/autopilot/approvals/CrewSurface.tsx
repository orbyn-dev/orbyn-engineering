import { useEffect, useId, useState } from "react";
import { routeHref, type CrewTab } from "../../../../product/state/route";
import { PageBar } from "../../../../product/ui/PageBar";
import { BoardView } from "../../board/BoardView";
import { useBoardFocus } from "../../board/focus";
import { CrewHome } from "../../home/CrewHome";
import { CrewProjectSetup } from "../../home/CrewProjectSetup";
import { LanesView } from "../../map/LanesView";
import { MapView } from "../../map/MapView";
import { CrewTabs } from "../../flow/live/CrewTabs";
import { FlowView } from "../../flow/live/FlowView";
import { ReviewTab } from "../review/ReviewTab";
import { ApprovalsTab } from "./ApprovalsTab";
import { BackgroundTab } from "./Background";
import { FirstRunBanner } from "./FirstRunBanner";
import { useRunFocus } from "./runFocus";
import { TrustTab } from "./Trust";
import { useCrewPreview } from "./useCrew";

const LEGACY_TABS = ["approvals", "trust", "background", "inbox", "review", "flow", "board", "map", "lanes"] as const;
const LABEL: Record<(typeof LEGACY_TABS)[number], string> = {
  approvals: "Approvals",
  trust: "Trust",
  background: "Background",
  inbox: "Inbox",
  review: "Review",
  flow: "Flow",
  board: "Board",
  map: "Map",
  lanes: "Lanes",
};
export const CREW_TABS: { id: CrewTab; label: string }[] = LEGACY_TABS.map((id) => ({ id, label: LABEL[id] }));

/**
 * The Crew screens this slice owns: the approval log, trust and background crews. Nothing is drawn while
 * Crew Preview is off. The other Crew tabs (Flow, Review and the rest) are built elsewhere and join this list.
 */
export function CrewSurface({ tab: opened, task }: { tab: CrewTab; task?: string }) {
  const on = useCrewPreview();
  // The tab is the screen's own state: the address follows it without a route change, so the tab list keeps focus.
  const [tab, setTab] = useState(opened);
  const [locatedTask, setLocatedTask] = useState(task);
  const select = (next: CrewTab) => {
    setTab(next);
    setLocatedTask(undefined);
    window.history.replaceState(window.history.state, "", routeHref({ name: "crew", tab: next }));
  };
  const id = useId();
  useEffect(() => {
    setTab(opened);
    setLocatedTask(task);
  }, [opened, task]);
  // A map node asked for its Board card: the Board tab opens (a click on its own link, never a load).
  const wantsBoard = useBoardFocus((state) => state.task !== null);
  useEffect(() => {
    if (wantsBoard && task === undefined) select("board");
    // `select` is rebuilt every render and only sets this screen's own tab.
  }, [wantsBoard, task]);
  // A Review queue item asked for its background run: switch to the Background tab even if CrewSurface stayed mounted.
  const wantsRun = useRunFocus((state) => state.id !== null);
  useEffect(() => {
    if (wantsRun) select("background");
  }, [wantsRun]);
  if (!on) return null;
  if (tab === "team" || tab === "activity" || tab === "inbox") {
    return <CrewHome initialTab={tab} />;
  }
  if (tab === "setup") {
    return <CrewProjectSetup />;
  }
  return (
    <div className="ap-surface">
      <PageBar actions={<a className="back-link ch-legacy-bar" href={routeHref({ name: "crew", tab: "team" })}>Crew home</a>}>
        <h1>Crew</h1>
      </PageBar>
      <FirstRunBanner />
      <CrewTabs tabs={CREW_TABS} active={tab} onSelect={select} base={id} />
      <div className="ap-panel" role="tabpanel" id={`${id}-panel`} aria-labelledby={`${id}-${tab}`}>
        {tab === "approvals" ? <ApprovalsTab /> : tab === "trust" ? <TrustTab /> : tab === "review" ? <ReviewTab /> : tab === "flow" ? <FlowView key={locatedTask ?? "list"} task={locatedTask} /> : tab === "board" ? <BoardView /> : tab === "map" ? <MapView /> : tab === "lanes" ? <LanesView /> : <BackgroundTab />}
      </div>
    </div>
  );
}
