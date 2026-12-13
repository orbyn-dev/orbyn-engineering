import { ChevronDown } from "lucide-react";
import { useEffect, useId, useMemo, useState, type JSX } from "react";
import type { ApiFailure } from "../../../api/client";
import { navigate, routeHref } from "../../../product/state/route";
import { useVisibleProjects, useWorkspace } from "../../../product/state/workspace";
import { Button } from "../../../ui/controls";
import type { BackgroundRead } from "../autopilot/approvals/backgroundModel";
import { useBotSessionFocus } from "../bot-faces";
import { useFlowCrews } from "../flow/live/useFlow";
import { NeedsYouInbox } from "../needsyou/NeedsYouInbox";
import { NeedsYouShared, useSharedNeeds } from "../needsyou/NeedsYouShared";
import {
  BackgroundActivityReader,
  CrewActivityTab,
  type ActivityFilter,
} from "./CrewActivityTab";
import { CrewTeamTab } from "./CrewTeamTab";
import { toCanonicalBotRole } from "./botRole";
import { useCrewProfiles, type CrewRoleConfig } from "./crewProfileStore";
import { useCrewActivityData } from "./useCrewActivityData";
import { useCrewTeamPresence } from "./useCrewTeamPresence";
import "./crewHome.css";

export type CrewHomeTab = "team" | "activity" | "inbox";

export interface CrewHomeProps {
  initialTab?: CrewHomeTab;
  initialFilter?: ActivityFilter;
  initialTaskId?: string;
  initialProjectId?: string;
}

const HOME_TABS: readonly { id: CrewHomeTab; label: string }[] = [
  { id: "team", label: "Team" },
  { id: "activity", label: "Activity" },
  { id: "inbox", label: "Inbox" },
];

/** Previews mount outside the shell. Share a single read across Team, Inbox and the badge there too. */
export function CrewHome(props: CrewHomeProps): JSX.Element {
  const shared = useSharedNeeds();
  const home = <CrewHomeContent {...props} />;
  return shared ? home : <NeedsYouShared>{home}</NeedsYouShared>;
}

function CrewHomeContent({
  initialTab = "team",
  initialFilter,
  initialTaskId,
  initialProjectId,
}: CrewHomeProps): JSX.Element {
  const [tab, setTab] = useState<CrewHomeTab>(initialTab);
  useEffect(() => {
    setTab(initialTab);
  }, [initialTab]);

  const visibleProjects = useVisibleProjects();
  const rawProjects = useWorkspace((state) => state.projects.data);
  const projects = useMemo(
    () =>
      visibleProjects ??
      rawProjects?.filter((project) => !project.library && !project.scratch) ??
      [],
    [visibleProjects, rawProjects],
  );

  const [pickedProjectId, setPickedProjectId] = useState<string | null>(
    initialProjectId ?? null,
  );
  useEffect(() => {
    if (initialProjectId !== undefined) {
      setPickedProjectId(initialProjectId || null);
    }
  }, [initialProjectId]);

  const defaultProject =
    projects.find((project) => project.is_git) ?? projects[0] ?? null;
  const selectedProject =
    (pickedProjectId
      ? projects.find((project) => project.id === pickedProjectId)
      : undefined) ?? defaultProject;
  const selectedProjectId = selectedProject?.id ?? null;

  const hydrateGlobal = useCrewProfiles((state) => state.hydrateGlobal);
  const hydrateProject = useCrewProfiles((state) => state.hydrateProject);
  const projectIdsKey = useMemo(() => projects.map((project) => project.id).join(","), [projects]);

  useEffect(() => {
    const ids = projectIdsKey ? projectIdsKey.split(",") : [];
    const abort = new AbortController();
    void (async () => {
      // Every project profile derives its roles from the global defaults, so the global
      // settings must settle first. One pass hydrates each project once, the selected one
      // included; asking for it again raced the profile already stored for it.
      await hydrateGlobal(abort.signal);
      if (abort.signal.aborted) return;
      await Promise.all(ids.map((id) => hydrateProject(id, abort.signal)));
    })();
    return () => abort.abort();
  }, [projectIdsKey, hydrateGlobal, hydrateProject]);

  const flowCrews = useFlowCrews();
  const [backgroundAttempt, setBackgroundAttempt] = useState(0);
  const [bgData, setBgData] = useState<BackgroundRead | null>(null);
  const [bgError, setBgError] = useState<ApiFailure | null>(null);
  const effectiveBgData = selectedProject?.is_git ? bgData : null;
  const effectiveBgError = selectedProject?.is_git ? bgError : null;
  useEffect(() => {
    if (!selectedProject?.is_git) {
      setBgData(null);
      setBgError(null);
    }
  }, [selectedProject?.id, selectedProject?.is_git]);

  const activityData = useCrewActivityData(selectedProject, flowCrews, effectiveBgData);
  const activityItems = activityData.items;
  const team = useCrewTeamPresence(tab === "team" ? selectedProjectId : null);
  const needs = useSharedNeeds()?.state;
  const inboxCount = needs?.status === "ready" ? needs.items.length : 0;
  const [requestId, setRequestId] = useState<string>();

  const baseId = useId();

  const selectTab = (next: CrewHomeTab, request?: string) => {
    setRequestId(request);
    setTab(next);
    window.history.replaceState(
      window.history.state,
      "",
      routeHref({ name: "crew", tab: next, ...(pickedProjectId && selectedProjectId ? { repo: selectedProjectId } : {}) }),
    );
  };

  const onTabKeyDown = (event: React.KeyboardEvent<HTMLDivElement>) => {
    const index = HOME_TABS.findIndex((entry) => entry.id === tab);
    if (index < 0) return;
    const nextIndex =
      event.key === "ArrowRight"
        ? (index + 1) % HOME_TABS.length
        : event.key === "ArrowLeft"
          ? (index - 1 + HOME_TABS.length) % HOME_TABS.length
          : event.key === "Home"
            ? 0
            : event.key === "End"
              ? HOME_TABS.length - 1
              : null;
    if (nextIndex === null) return;
    event.preventDefault();
    const target = HOME_TABS[nextIndex]!;
    document.getElementById(`${baseId}-${target.id}`)?.focus();
    selectTab(target.id);
  };

  const handleOpenSession = (role: CrewRoleConfig, threadId?: string) => {
    if (!threadId) {
      navigate({ name: "new", projectId: selectedProjectId });
      return;
    }

    if (role.role !== "chief") {
      useBotSessionFocus.getState().focus({
        id: role.id,
        role: toCanonicalBotRole(role.role),
        parentThreadId: threadId,
        threadId,
        name: role.name,
        label: role.name,
      });
    } else {
      useBotSessionFocus.getState().clear();
    }
    navigate({ name: "thread", id: threadId });
  };

  const handleSetup = (projectId: string) => {
    navigate({ name: "crew", tab: "setup", repo: projectId });
  };

  const handleAddBot = () => {
    navigate({
      name: "crew",
      tab: "setup",
      ...(selectedProjectId ? { repo: selectedProjectId } : {}),
    });
  };

  const countFor = (id: CrewHomeTab): number =>
    id === "activity" ? activityItems.length : id === "inbox" ? inboxCount : 0;

  return (
    <div className="ch-root">
      {selectedProject?.is_git ? (
        <BackgroundActivityReader
          key={backgroundAttempt}
          projectId={selectedProject.id}
          onData={setBgData}
          onError={setBgError}
        />
      ) : null}

      <header className="topbar ch-header">
        <div className="ch-header-left">
          <h1 className="ch-title">Crew</h1>
          <div className="ch-project-wrap">
            <select
              aria-label="Project"
              className="ch-project-select"
              value={selectedProjectId ?? ""}
              disabled={projects.length === 0}
              onChange={(event) => {
                const repo = event.target.value;
                setPickedProjectId(repo);
                const filter = new URLSearchParams(window.location.hash.split("?")[1]).get("filter");
                window.history.replaceState(window.history.state, "", routeHref({
                  name: "crew", tab, repo, ...(tab === "activity" && filter === "reviewer" ? { filter } : {}),
                }));
              }}
            >
              {projects.length === 0 ? (
                <option value="">No projects</option>
              ) : (
                projects.map((project) => (
                  <option key={project.id} value={project.id}>
                    {project.name}
                  </option>
                ))
              )}
            </select>
            <ChevronDown
              size={14}
              aria-hidden="true"
              className="ch-project-chevron"
            />
          </div>

          <div
            className="ch-tabs"
            role="tablist"
            aria-label="Crew"
            onKeyDown={onTabKeyDown}
          >
            {HOME_TABS.map((entry) => {
              const count = countFor(entry.id);
              const selected = tab === entry.id;
              return (
                <button
                  key={entry.id}
                  id={`${baseId}-${entry.id}`}
                  type="button"
                  role="tab"
                  className="ch-tab"
                  aria-selected={selected}
                  aria-controls={`${baseId}-panel`}
                  tabIndex={selected ? 0 : -1}
                  onClick={() => selectTab(entry.id)}
                >
                  <span>{entry.label}</span>
                  {count > 0 ? (
                    <span className="ch-tab-pill" title={entry.id === "activity" ? "Loaded activity only" : undefined}>{count}</span>
                  ) : null}
                </button>
              );
            })}
          </div>
        </div>

        <div className="ch-header-actions">
          <Button tone="primary" small onClick={handleAddBot}>
            + Add bot
          </Button>
        </div>
      </header>

      <div
        id={`${baseId}-panel`}
        role="tabpanel"
        aria-labelledby={`${baseId}-${tab}`}
        className="ch-body-flush"
      >
        {tab === "team" ? (
          <CrewTeamTab
            projectId={selectedProjectId}
            projects={projects}
            team={team}
            needs={needs}
            onReviewRequest={(id) => selectTab("inbox", id)}
            onOpenSession={handleOpenSession}
            onEditRole={(id) =>
              navigate({
                name: "crew",
                tab: "setup",
                ...(id ? { repo: id } : {}),
              })
            }
            onSetupProject={handleSetup}
          />
        ) : tab === "activity" ? (
          <CrewActivityTab
            project={selectedProject}
            flowCrews={flowCrews}
            bgRead={effectiveBgData}
            bgError={effectiveBgError}
            activityData={activityData}
            onRetryBackground={() => setBackgroundAttempt((value) => value + 1)}
            initialFilter={initialFilter}
            initialTaskId={initialTaskId}
          />
        ) : (
          <NeedsYouInbox requestId={requestId} />
        )}
      </div>
    </div>
  );
}
