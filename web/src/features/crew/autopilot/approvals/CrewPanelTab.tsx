import { useCallback, useEffect, useId, useState, type KeyboardEvent } from "react";
import { navigate } from "../../../../product/state/route";
import { Empty, ErrorState, Loading } from "../../../../product/ui/states";
import { Button } from "../../../../ui/controls";
import { CompactCapacity } from "../../capacity/live/CompactCapacity";
import { CompactCoverage } from "../../capacity/live/CompactCoverage";
import type { Period } from "../../dashboard/contract";
import { LiveDashboard } from "../../dashboard/LiveDashboard";
import { MergeQueueView } from "../review/MergeQueueView";
import { useRepo } from "./AutonomyAreas";
import { BackgroundCards } from "./Background";
import { backgroundView } from "./backgroundModel";
import { useCrewPanelFocus, type CrewPanelView } from "./crewPanelFocus";
import { useBackground } from "./useBackground";
import { useWatchFocus } from "./watchFocus";
import "../../shared/design.css";
import "./autopilot.css";

const PANEL_VIEWS: readonly { id: CrewPanelView; label: string }[] = [
  { id: "background", label: "Background" },
  { id: "merge-queue", label: "Merge queue" },
  { id: "dashboard", label: "Dashboard" },
  { id: "capacity", label: "Capacity" },
  { id: "coverage", label: "Coverage" },
];

/**
 * The Crew tab in the side panel (Crew Designs `background-narrow-panel`, `mergequeue-narrow-panel`, `dash-narrow-panel`,
 * `capacity-narrow-panel`, and `capacity-coverage-narrow-panel`): its own header, the Crew views (`Background`,
 * `Merge queue`, `Dashboard`, `Capacity`, and `Coverage`), and the active view's compact cards. Read-only: Open in
 * Crew and cards only navigate; a Background watch card also asks the Background tab for that watch.
 */
export function CrewPanelTab() {
  const repo = useRepo();
  const baseId = useId();
  const [view, setView] = useState<CrewPanelView>(() => useCrewPanelFocus.getState().view ?? "background");
  const [dashChoice, setDashChoice] = useState<{ repo: string; days: Period } | null>(null);
  const [capProject, setCapProject] = useState<string | null>(null);
  const asked = useCrewPanelFocus((state) => state.view);

  const rememberDash = useCallback((chosenRepo: string, days: Period) => {
    setDashChoice((prev) => (prev?.repo === chosenRepo && prev?.days === days ? prev : { repo: chosenRepo, days }));
  }, []);

  useEffect(() => {
    if (asked === null) return;
    setView(asked);
    useCrewPanelFocus.getState().clear();
  }, [asked]);

  const openMergeQueueInCrew = () => navigate({ name: "crew", tab: "review", view: "merge-queue" });

  const openInCrew = () => {
    if (view === "background") {
      navigate({ name: "crew", tab: "background" });
    } else if (view === "merge-queue") {
      openMergeQueueInCrew();
    } else if (view === "dashboard") {
      navigate({
        name: "crew",
        tab: "review",
        view: "dashboard",
        ...(dashChoice ? { repo: dashChoice.repo, days: dashChoice.days } : {}),
      });
    } else if (view === "capacity") {
      navigate({ name: "crew", tab: "review" });
    } else {
      navigate({
        name: "settings",
        section: "crew",
        crewPage: "coverage",
        ...(capProject ? { repo: capProject } : {}),
      });
    }
  };

  const onTabKey = (event: KeyboardEvent<HTMLElement>) => {
    const active = PANEL_VIEWS.findIndex((entry) => `${baseId}-tab-${entry.id}` === (document.activeElement as HTMLElement | null)?.id);
    if (active < 0) return;
    const next =
      event.key === "ArrowRight" ? (active + 1) % PANEL_VIEWS.length
      : event.key === "ArrowLeft" ? (active - 1 + PANEL_VIEWS.length) % PANEL_VIEWS.length
      : event.key === "Home" ? 0
      : event.key === "End" ? PANEL_VIEWS.length - 1
      : -1;
    if (next < 0) return;
    event.preventDefault();
    const target = PANEL_VIEWS[next]!;
    setView(target.id);
    document.getElementById(`${baseId}-tab-${target.id}`)?.focus();
  };

  return (
    <section className="ap-crew-tab" aria-label="Crew">
      <div className="cx-phd2">
        <span className="cx-cwpv" style={{ marginLeft: 0 }}>Preview</span>
        <span className="cx-pha">
          <Button small tone="quiet" onClick={openInCrew}>
            Open in Crew
          </Button>
        </span>
      </div>
      <div className="cx-cwpseg" style={{ padding: "8px 10px", flex: "none" }}>
        <div className="cx-segx" role="tablist" aria-label="Crew views" onKeyDown={onTabKey}>
          {PANEL_VIEWS.map((entry) => (
            <button
              key={entry.id}
              type="button"
              role="tab"
              id={`${baseId}-tab-${entry.id}`}
              aria-selected={view === entry.id}
              aria-controls={`${baseId}-panel`}
              tabIndex={view === entry.id ? 0 : -1}
              className={view === entry.id ? "cx-on" : undefined}
              onClick={() => setView(entry.id)}
            >
              {entry.label}
            </button>
          ))}
        </div>
      </div>
      <div id={`${baseId}-panel`} role="tabpanel" aria-labelledby={`${baseId}-tab-${view}`}>
        {view === "merge-queue" ? (
          <MergeQueueView compact onOpenInCrew={openMergeQueueInCrew} />
        ) : view === "dashboard" ? (
          <LiveDashboard
            compact
            wanted={dashChoice?.repo}
            wantedDays={dashChoice?.days}
            onChoice={rememberDash}
            onResolved={rememberDash}
          />
        ) : view === "capacity" ? (
          <CompactCapacity initial={capProject ?? undefined} onProjectChange={setCapProject} />
        ) : view === "coverage" ? (
          <CompactCoverage initial={capProject ?? undefined} onProjectChange={setCapProject} />
        ) : repo === "loading" ? (
          <Loading label="Reading background crews" rows={4} />
        ) : repo === null ? (
          <Empty title="No git project">
            <p>Background crews belong to a git project.</p>
          </Empty>
        ) : (
          <Crews project={repo.id} />
        )}
      </div>
    </section>
  );
}

function Crews({ project }: { project: string }) {
  const read = useBackground(project);
  if (read.status === "loading") return <Loading label="Reading background crews" rows={4} />;
  if (!read.data) return <ErrorState title="Can’t read background crews" failure={read.error!} onRetry={() => void read.reload()} />;
  const view = backgroundView(read.data, new Date());
  if (view.crews.length === 0) {
    return (
      <Empty title="No background crews yet">
        <p>A background crew starts when something happens in the repo, like CI failing or a dependency update, runs the whole flow, and waits for your review.</p>
      </Empty>
    );
  }
  return (
    <BackgroundCards
      crews={view.crews}
      onOpen={(crew) => {
        if (crew.watch) useWatchFocus.getState().ask(crew.id, project);
        navigate({ name: "crew", tab: "background" });
      }}
    />
  );
}
