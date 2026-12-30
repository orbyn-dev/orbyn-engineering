import { readProjects } from "../../../lib/async/readProjects";
import { useMediaQuery } from "../../../lib/useLayout";
import { useEffect, useId, useMemo, useRef, useState, type JSX } from "react";
import type { ApiFailure } from "../../../api/client";
import type { Project } from "../../../api/types";
import { navigate, redirect, type CrewReviewView } from "../../../product/state/route";
import { NarrowBack } from "../../../product/ui/states";
import { useVisibleProjects, useWorkspace } from "../../../product/state/workspace";
import { NativeButton, NativeSelect, type NativeSelectOption } from "../../../ui/native";
import type { BackgroundRead } from "../autopilot/approvals/backgroundModel";
import { useBotSessionFocus } from "../bot-faces";
import { useFlowCrews } from "../flow/live/useFlow";
import { NeedsYouInbox } from "../needsyou/NeedsYouInbox";
import { NeedsYouShared, useSharedNeeds } from "../needsyou/NeedsYouShared";
import { MergeQueueView } from "../autopilot/review/MergeQueueView";
import { LiveDashboard } from "../dashboard/LiveDashboard";
import { RecordDestination } from "../nextgen/ActivityRecords";
import { EmptyState } from "../autopilot/review/Parts";
import type { ActivityFilter } from "./crewActivityModel";
import {
  BackgroundActivityReader,
  CrewActivityTab,
} from "./CrewActivityTab";
import { CrewTeamTab } from "./CrewTeamTab";
import { toCanonicalBotRole } from "./botRole";
import { useCrewProfiles, type CrewRoleConfig } from "./crewProfileStore";
import { useCrewActivityData } from "./useCrewActivityData";
import { useCrewTeamPresence } from "./useCrewTeamPresence";
import "./crewHome.css";
import "./styles/projectCrew.css";
import "../redesign/crewRedesign.css";

export type CrewHomeTab = "team" | "activity" | "inbox";

export interface CrewHomeProps {
  initialTab?: CrewHomeTab;
  initialFilter?: ActivityFilter | "watches";
  initialView?: CrewReviewView;
  initialTaskId?: string;
  initialProjectId?: string;
}

const MISSING_PROJECT_SENTINEL = "__crew_missing_project__";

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
  initialView,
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
    if (initialProjectId !== undefined || initialTab === "inbox") {
      setPickedProjectId(initialProjectId || null);
    }
  }, [initialProjectId, initialTab]);

  const isDashboardView = tab === "activity" && initialView === "dashboard";
  const dashboardAllProjects = isDashboardView && pickedProjectId === "*";
  const defaultProject =
    projects.find((project) => project.is_git) ?? projects[0] ?? null;
  const selectedProject =
    dashboardAllProjects
      ? null
      : pickedProjectId
        ? projects.find((project) => project.id === pickedProjectId) ?? null
        : tab === "inbox"
          ? null
          : defaultProject;
  const missingProject = Boolean(pickedProjectId && !dashboardAllProjects && !selectedProject && rawProjects !== null);
  const selectedProjectId = selectedProject?.id ?? null;
  const lastRealProjectRef = useRef<string | null>(null);
  if (selectedProjectId) lastRealProjectRef.current = selectedProjectId;

  useEffect(() => {
    if (!isDashboardView && pickedProjectId === "*") {
      setPickedProjectId(tab === "inbox" ? null : lastRealProjectRef.current ?? defaultProject?.id ?? null);
    }
  }, [isDashboardView, pickedProjectId, tab, defaultProject?.id]);

  const hydrateGlobal = useCrewProfiles((state) => state.hydrateGlobal);
  const hydrateProject = useCrewProfiles((state) => state.hydrateProject);
  const projectIdsKey = useMemo(() => projects.map((project) => project.id).join(","), [projects]);

  useEffect(() => {
    if (tab === "inbox") return;
    const ids = projectIdsKey ? projectIdsKey.split(",") : [];
    const abort = new AbortController();
    void (async () => {
      // Every project profile derives its roles from the global defaults, so the global
      // settings must settle first. One pass hydrates each project once, the selected one
      // included; asking for it again raced the profile already stored for it.
      await hydrateGlobal(abort.signal);
      if (abort.signal.aborted) return;
      await readProjects(ids, (id) => hydrateProject(id, abort.signal), abort.signal);
    })();
    return () => abort.abort();
  }, [projectIdsKey, hydrateGlobal, hydrateProject, tab]);

  const team = useCrewTeamPresence(tab === "team" ? selectedProjectId : null);
  const shared = useSharedNeeds();
  const needs = shared?.state;
  const inboxCount = needs?.status === "ready"
    ? needs.globalCount ?? needs.items.filter((item) => item.kind !== "autonomy").length
    : 0;
  const requestId = tab === "inbox" ? shared?.requestId : undefined;
  const setRequestId = shared?.setRequestId;
  useEffect(() => {
    if (tab !== "inbox") setRequestId?.(undefined);
  }, [tab, setRequestId]);

  const baseId = useId();

  const selectTab = (next: CrewHomeTab, request?: string) => {
    setRequestId?.(request);
    setTab(next);
    const leavingDashboardAll = pickedProjectId === "*";
    const resolvedReal = lastRealProjectRef.current ?? defaultProject?.id ?? null;
    if (leavingDashboardAll) {
      setPickedProjectId(next === "inbox" ? null : resolvedReal);
    }
    const repo = leavingDashboardAll
      ? next === "inbox" ? undefined : resolvedReal ?? undefined
      : pickedProjectId && selectedProjectId
        ? selectedProjectId
        : tab === "inbox" && next !== "inbox"
          ? shared?.project ?? undefined
          : undefined;
    redirect({ name: "crew", tab: next, ...(repo ? { repo } : {}) });
  };

  const backToActivity = () => {
    const resolved = pickedProjectId === "*"
      ? lastRealProjectRef.current ?? defaultProject?.id ?? null
      : selectedProjectId;
    if (pickedProjectId === "*") setPickedProjectId(resolved);
    redirect({ name: "crew", tab: "activity", ...(resolved ? { repo: resolved } : {}) });
  };

  const handleDashboardChoice = (next: string, period: 30 | 60 | 90) => {
    const hashFilter = new URLSearchParams(window.location.hash.split("?")[1]).get("filter");
    const activeFilter = hashFilter === "reviewer" || initialFilter === "reviewer" ? "reviewer" : undefined;
    const repo = next || undefined;
    setPickedProjectId(next === "*" ? "*" : next);
    redirect({
      name: "crew",
      tab: "activity",
      view: "dashboard",
      ...(activeFilter ? { filter: activeFilter } : {}),
      ...(repo ? { repo } : {}),
      days: period,
    });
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
      if (role.role !== "chief") return;
      useBotSessionFocus.getState().clear();
      navigate({ name: "new", projectId: selectedProjectId });
      return;
    }

    if (role.role !== "chief") {
      useBotSessionFocus.getState().focus({
        id: role.id,
        role: toCanonicalBotRole(role.role),
        faceStyle: role.faceStyle,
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
    id === "inbox" ? inboxCount : 0;

  const projectOptions = useMemo<NativeSelectOption[]>(
    () =>
      projects.map((project) => ({
        value: project.id,
        label: project.name,
      })),
    [projects],
  );
  const projectPickerOptions = useMemo<NativeSelectOption[]>(
    () =>
      tab === "inbox"
        ? [{ value: "", label: "All projects" }, ...projectOptions]
        : isDashboardView
          ? [{ value: "*", label: "All projects" }, ...projectOptions]
          : projectOptions,
    [tab, isDashboardView, projectOptions],
  );
  const hasAlternativeProjects = projects.length > 0;
  const headerPickerHidden = useMediaQuery("(max-width: 420px)");
  const missingPickerId = `${baseId}-missing-project`;

  const handleSelectProject = (repo: string) => {
    setPickedProjectId(repo || null);
    const filter = new URLSearchParams(window.location.hash.split("?")[1]).get("filter");
    setRequestId?.(undefined);
    const routeRepo = repo && (repo !== "*" || isDashboardView) ? repo : undefined;
    redirect({
      name: "crew", tab, ...(routeRepo ? { repo: routeRepo } : {}),
      ...(tab === "activity" && (filter === "reviewer" || filter === "watches") ? { filter } : {}),
      ...(tab === "activity" && initialView !== undefined ? { view: initialView } : {}),
    });
  };

  return (
    <div className="ch-root project-crew" data-tab={tab}>
      <header className="topbar ch-header">
        <div className="ch-header-left">
          <NarrowBack />
          <h1 className="ch-title" data-page-title tabIndex={-1}>{tab === "inbox" ? "Inbox" : tab === "activity" ? "Project activity" : "Project Crew"}</h1>
          <div className="ch-project-wrap">
            <NativeSelect
              options={projectPickerOptions}
              value={missingProject ? MISSING_PROJECT_SENTINEL : dashboardAllProjects ? "*" : selectedProjectId ?? ""}
              onChange={handleSelectProject}
              placeholder={missingProject ? "Select a project" : tab === "inbox" || isDashboardView ? "All projects" : "No projects"}
              ariaLabel="Project"
              disabled={!hasAlternativeProjects}
              className="cr-project-select"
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

        {tab === "team" ? <div className="ch-header-actions">
          <NativeButton variant="primary" size="sm" disabled={!selectedProjectId} onClick={handleAddBot}>
            + Add bot
          </NativeButton>
        </div> : null}
      </header>

      <div
        id={`${baseId}-panel`}
        role="tabpanel"
        aria-labelledby={`${baseId}-${tab}`}
        className="ch-body-flush"
      >
        {missingProject ? (
          <div className="ch-body ch-missing-project">
            {hasAlternativeProjects ? (
              <>
                <p className="ch-missing-project-message" role="status">
                  This project is unavailable. Choose another project to continue.
                </p>
                {headerPickerHidden ? (
                  <div className="ch-missing-project-picker">
                    <label className="ch-missing-project-label" htmlFor={missingPickerId}>
                      Project
                    </label>
                    <NativeSelect
                      id={missingPickerId}
                      options={projectPickerOptions}
                      value={MISSING_PROJECT_SENTINEL}
                      onChange={handleSelectProject}
                      placeholder="Select a project"
                      ariaLabel="Project"
                      className="ch-missing-project-select"
                    />
                  </div>
                ) : null}
              </>
            ) : (
              <div className="ch-missing-project-empty" role="status">
                <strong className="ch-missing-project-title">This project is unavailable</strong>
                <p className="ch-missing-project-message">
                  No other projects are available yet. Open a project to continue.
                </p>
              </div>
            )}
          </div>
        ) : tab === "team" ? (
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
          initialView === "merge-queue" ? (
            <div className="ch-body">
              <MergeQueueView onBack={backToActivity} />
            </div>
          ) : initialView === "dashboard" ? (
            <div className="ch-body">
              <div className="ch-subview-bar">
                <NativeButton variant="ghost" size="sm" onClick={backToActivity}>
                  ← Back to Activity
                </NativeButton>
              </div>
              <LiveDashboard
                wanted={dashboardAllProjects ? "*" : selectedProjectId ?? undefined}
                hideProjectMenu
                showProjectName={headerPickerHidden}
                hideNeedsYou
                onChoice={handleDashboardChoice}
              />
            </div>
          ) : initialView === "digest" ? (
            <div className="ch-body">
              {selectedProjectId ? (
                <RecordDestination
                  key={`${selectedProjectId}-while-away`}
                  projectId={selectedProjectId}
                  destination="while-away"
                  onBack={backToActivity}
                />
              ) : (
                <EmptyState
                  heading="No project selected for digest"
                  text="Choose a project to view its return briefing and outcome digest."
                  action={
                    <NativeButton variant="secondary" size="sm" onClick={backToActivity}>
                      ← Back to Activity
                    </NativeButton>
                  }
                />
              )}
            </div>
          ) : (
            <CrewActivityPanel
              key={selectedProjectId ?? "none"}
              project={selectedProject}
              initialFilter={initialFilter}
              initialTaskId={initialTaskId}
            />
          )
        ) : (
          <NeedsYouInbox requestId={requestId} />
        )}
      </div>
    </div>
  );
}

/** Deferred Activity data host: only mounts flow/background/channel readers when Activity is active. */
function CrewActivityPanel({
  project,
  initialFilter,
  initialTaskId,
}: {
  project: Project | null;
  initialFilter?: ActivityFilter | "watches";
  initialTaskId?: string;
}): JSX.Element {
  const flowCrews = useFlowCrews();
  const [backgroundAttempt, setBackgroundAttempt] = useState(0);
  const [bgData, setBgData] = useState<BackgroundRead | null>(null);
  const [bgError, setBgError] = useState<ApiFailure | null>(null);
  const effectiveBgData = project?.is_git ? bgData : null;
  const effectiveBgError = project?.is_git ? bgError : null;

  useEffect(() => {
    if (!project?.is_git) {
      setBgData(null);
      setBgError(null);
    }
  }, [project?.id, project?.is_git]);

  const activityData = useCrewActivityData(project, flowCrews, effectiveBgData);


  return (
    <>
      {project?.is_git ? (
        <BackgroundActivityReader
          key={backgroundAttempt}
          projectId={project.id}
          onData={setBgData}
          onError={setBgError}
        />
      ) : null}
      <CrewActivityTab
        project={project}
        flowCrews={flowCrews}
        bgRead={effectiveBgData}
        bgError={effectiveBgError}
        activityData={activityData}
        onRetryBackground={() => setBackgroundAttempt((value) => value + 1)}
        initialFilter={initialFilter}
        initialTaskId={initialTaskId}
      />
    </>
  );
}
