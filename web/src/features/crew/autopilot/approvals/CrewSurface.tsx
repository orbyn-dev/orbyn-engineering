import { useEffect, useState } from "react";
import "../../../../styles/thread-ask.css";
import "../../../../styles/thread-panels.css";
import "../../../../styles/panels/panel-surface.css";
import "../../../../styles/model-picker.css";
import "../../../../styles/diff.css";
import "../../../../styles/toolcalls.css";
import "../../../../styles/detailsCard.css";
import "../../../../styles/panelTabs.css";
import "../../../../styles/panelStrip.css";
import "../../../../styles/review.css";
import "../../../../styles/pages.css";
import { canonicalCrewRoute, navigate, routeHref, useRoute, type CrewTab } from "../../../../product/state/route";
import { LinkButton } from "../../../../ui/controls";
import { useBoardFocus } from "../../board/focus";
import { CrewHome } from "../../home/CrewHome";
import { CrewProjectSetup } from "../../home/CrewProjectSetup";
import { useRunFocus } from "./runFocus";
import { useCrewFlag } from "../../flow/live/useCrewFlag";

export const CREW_TABS: { id: CrewTab; label: string }[] = [
  { id: "team", label: "Team" },
  { id: "activity", label: "Activity" },
  { id: "inbox", label: "Inbox" },
];

const LEGACY_CREW_HASH = /^#\/(?:crew\/(?:flow|board|map|lanes|background|review|approvals|trust|review-gate|review_gate)(?:[/?#]|$)|settings\/crew\/dashboard(?:[/?#]|$))/;

/**
 * The Crew surface: draws a centered off-state screen linking to Settings › Crew & Bots while Crew Preview is off.
 * Legacy 9-tab Crew routes canonicalize into the 3-tab Crew home (`team`, `activity`, `inbox`) or `setup`.
 */
export function CrewSurface({ tab: opened, task }: { tab: CrewTab; task?: string }) {
  const on = useCrewFlag();
  const route = useRoute();
  const [focusTab, setFocusTab] = useState<"activity" | null>(null);

  useEffect(() => {
    setFocusTab(null);
  }, [opened, task]);

  const canonical = canonicalCrewRoute({
    name: "crew",
    tab: opened,
    ...(task !== undefined ? { task } : {}),
    ...(route.name === "crew"
      ? {
          ...(route.filter !== undefined ? { filter: route.filter } : {}),
          ...(route.view !== undefined ? { view: route.view } : {}),
          ...(route.repo !== undefined ? { repo: route.repo } : {}),
        }
      : {}),
  });

  const currentHash = typeof window !== "undefined" ? window.location.hash : "";
  const canonicalHref = routeHref(canonical);
  useEffect(() => {
    if (!on) return;
    if (LEGACY_CREW_HASH.test(window.location.hash) && window.location.hash !== canonicalHref) {
      window.history.replaceState(window.history.state, "", canonicalHref);
      window.dispatchEvent(new HashChangeEvent("hashchange"));
    }
  }, [on, opened, canonicalHref, currentHash]);

  const wantsBoard = useBoardFocus((state) => state.task !== null);
  useEffect(() => {
    if (wantsBoard) {
      useBoardFocus.getState().clear();
    }
  }, [wantsBoard]);

  const wantsRun = useRunFocus((state) => state.id !== null);
  useEffect(() => {
    if (wantsRun) {
      useRunFocus.getState().clear();
      setFocusTab("activity");
    }
  }, [wantsRun]);

  if (!on) {
    return (
      <div className="page page-centered">
        <div className="empty">
          <h1 className="empty-title" data-page-title tabIndex={-1}>
            Crew is turned off
          </h1>
          <p className="lede">
            Turn on Crew in Settings › Crew &amp; Bots to coordinate specialist teammates here.
          </p>
          <LinkButton
            tone="primary"
            href={routeHref({ name: "settings", section: "crew" })}
            onClick={(event) => {
              if (!event.metaKey && !event.ctrlKey && !event.shiftKey && !event.altKey) {
                event.preventDefault();
                navigate({ name: "settings", section: "crew" });
              }
            }}
          >
            Open Settings › Crew &amp; Bots
          </LinkButton>
        </div>
      </div>
    );
  }
  if (canonical.tab === "setup") {
    return <CrewProjectSetup />;
  }
  const homeTab: "team" | "activity" | "inbox" =
    focusTab ?? (canonical.tab === "activity" || canonical.tab === "inbox" ? canonical.tab : "team");
  return (
    <CrewHome
      initialTab={homeTab}
      initialFilter={canonical.filter}
      initialView={canonical.view}
      initialTaskId={canonical.task}
      initialProjectId={canonical.repo}
    />
  );
}
