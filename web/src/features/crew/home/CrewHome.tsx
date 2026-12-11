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
import { useSharedNeeds } from "../needsyou/NeedsYouShared";
import { useNeedsYou } from "../needsyou/useNeedsYou";
import {
  BackgroundActivityReader,
  CrewActivityTab,
  type ActivityFilter,
} from "./CrewActivityTab";
import { CrewTeamTab } from "./CrewTeamTab";
import { toCanonicalBotRole } from "./botRole";
import { friendlyTaskTitle } from "./crewFormat";
import { useCrewProfiles, type CrewRoleConfig } from "./crewProfileStore";
import { useCrewActivityData } from "./useCrewActivityData";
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

function AloneNeedsCount({
  projectId,
  onCount,
}: {
  projectId: string | null;
  onCount(count: number): void;
}): null {
  const state = useNeedsYou(projectId);
  const count = state.status === "ready" ? state.items.length : 0;
  useEffect(() => {
    onCount(count);
  }, [count, onCount]);
  return null;
}

export function CrewHome({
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
  const threadsMap = useWorkspace((state) => state.threads);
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
    const abort = new AbortController();
    void hydrateGlobal(abort.signal);
    return () => abort.abort();
  }, [hydrateGlobal]);

  useEffect(() => {
    const ids = projectIdsKey ? projectIdsKey.split(",") : [];
    if (ids.length === 0) return;
    const abort = new AbortController();
    for (const id of ids) {
      void hydrateProject(id, abort.signal);
    }
    return () => abort.abort();
  }, [projectIdsKey, hydrateProject]);

  useEffect(() => {
    if (!selectedProjectId) return;
    const abort = new AbortController();
    void hydrateProject(selectedProjectId, abort.signal);
    return () => abort.abort();
  }, [selectedProjectId, hydrateProject]);

  const flowCrews = useFlowCrews();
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
  const activeCrews = useMemo(
    () => (flowCrews.data ?? []).filter((crew) => crew.tasks > crew.finished),
    [flowCrews.data],
  );
  const activeLabel = activeCrews[0]
    ? friendlyTaskTitle(activeCrews[0].label, "Active team run")
    : undefined;

  const sharedNeeds = useSharedNeeds();
  const [aloneNeedsCount, setAloneNeedsCount] = useState(0);
  const inboxCount = sharedNeeds
    ? sharedNeeds.state.status === "ready"
      ? sharedNeeds.state.items.length
      : 0
    : aloneNeedsCount;

  const baseId = useId();

  const selectTab = (next: CrewHomeTab) => {
    setTab(next);
    window.history.replaceState(
      window.history.state,
      "",
      routeHref({ name: "crew", tab: next }),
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

  const handleOpenSession = (role: CrewRoleConfig) => {
    const parentThread = selectedProjectId
      ? Object.values(threadsMap)
          .filter(
            (thread) =>
              thread.project_id === selectedProjectId &&
              !thread.scratch &&
              !thread.lifecycle?.archived_at &&
              !thread.lifecycle?.settled_at &&
              !thread.lifecycle?.parent_thread_id &&
              thread.lifecycle?.relation !== "subagent",
          )
          .sort((a, b) => {
            const ta = Date.parse(a.updated_at || a.created_at) || 0;
            const tb = Date.parse(b.updated_at || b.created_at) || 0;
            return tb - ta;
          })[0]
      : undefined;

    if (parentThread) {
      if (role.role !== "chief") {
        useBotSessionFocus.getState().focus({
          id: role.id,
          role: toCanonicalBotRole(role.role),
          parentThreadId: parentThread.id,
          threadId: parentThread.id,
          name: role.name,
          label: role.name,
        });
      } else {
        useBotSessionFocus.getState().clear();
      }
      navigate({ name: "thread", id: parentThread.id });
      return;
    }

    if (activityItems.length > 0) {
      selectTab("activity");
      return;
    }

    navigate({ name: "new", projectId: selectedProjectId });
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
      {!sharedNeeds ? (
        <AloneNeedsCount
          projectId={selectedProjectId}
          onCount={setAloneNeedsCount}
        />
      ) : null}
      {selectedProject?.is_git ? (
        <BackgroundActivityReader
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
              onChange={(event) => setPickedProjectId(event.target.value)}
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
                    <span className="ch-tab-pill">{count}</span>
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
            activeCrewsCount={activeCrews.length}
            activeLabel={activeLabel}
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
            initialFilter={initialFilter}
            initialTaskId={initialTaskId}
          />
        ) : (
          <NeedsYouInbox />
        )}
      </div>
    </div>
  );
}
