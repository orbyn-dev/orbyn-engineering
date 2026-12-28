import "./styles/activityReports.css";
import { usageLimitCopy } from "../../../lib/format";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type JSX } from "react";
import type { ApiFailure } from "../../../api/client";
import type { Project } from "../../../api/types";
import { useActivityReconnect, visibleTaskWrite } from "../writes/useActivityReconnect";
import { useConnection } from "../../../product/state/connection";
import { SemReviewCertificate } from "../../../product/sem/SemReviewCertificate";
import { navigate, routeHref, useRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { Empty, ErrorState, Loading } from "../../../product/ui/states";
import { Button } from "../../../ui/controls";
import type { BackgroundRead } from "../autopilot/approvals/backgroundModel";
import { BackgroundTab } from "../autopilot/approvals/Background";
import { useBackground } from "../autopilot/approvals/useBackground";
import { useWatchFocus } from "../autopilot/approvals/watchFocus";
import { BotFace, useBotSessionFocus, type BotReaction } from "../bot-faces";
import { useFlowCrews } from "../flow/live/useFlow";
import { runWrite, useWrites } from "../writes/store";
import { StepWatchHistory } from "../stepWatch/StepWatches";
import { ActivityRecords, RecordDestination, type RecordDestination as RecordDestinationId } from "../nextgen/ActivityRecords";
import { CrewGoalActivity } from "./CrewGoalActivity";
import { RunDiagramAction } from "./RunDiagram";
import { CrewTaskDetailDrawer } from "./CrewTaskDetailDrawer";
import {
  OUTCOME_FOR_STATUS,
  type ActivityBot,
  type ActivityFilter,
  type ActivityItem,
} from "./crewActivityModel";
import { PLAIN_STATUS, botStateForPlainStatus } from "./crewFormat";
import { resolveConfiguredBotAvatar } from "./crewProfileModel";
import { useCrewProfiles, type CrewGlobalDefaults, type ProjectCrewProfile } from "./crewProfileStore";
import { useCrewActivityData, type CrewActivityData } from "./useCrewActivityData";
import { ActivityProofRows } from "./proof/ProofRows";
import type { ProofRow } from "./proof/proofRowsModel";
import { ActivityRunRows } from "./continuity/ActivityRunRows";
import { liveBotIdsFromItems, type ActivityRunRow } from "./continuity/activityRunRowsModel";
import { useActivityRunRows } from "./continuity/useActivityRunRows";
import { liveHumanStopOf, useLiveHumanStopsRevision } from "../shared/liveStop";
import { useProjectProofRows } from "./proof/useProjectProofRows";

export function BackgroundActivityReader({
  projectId,
  onData,
  onError,
}: {
  projectId: string;
  onData(data: BackgroundRead | null): void;
  onError?(failure: ApiFailure | null): void;
}): null {
  const read = useBackground(projectId);
  useEffect(() => {
    onData(read.data ?? null);
    return () => onData(null);
  }, [read.data, onData]);
  useEffect(() => {
    onError?.(read.status === "error" ? read.error : null);
    return () => onError?.(null);
  }, [read.status, read.error, onError]);
  return null;
}

export interface CrewActivityTabProps {
  project: Project | null;
  flowCrews?: ReturnType<typeof useFlowCrews>;
  bgRead?: BackgroundRead | null;
  bgError?: ApiFailure | null;
  activityData?: CrewActivityData;
  onRetryBackground?: () => void;
  initialFilter?: ActivityFilter | "watches";
  initialTaskId?: string;
  /** Test/preview override: rows already built from proofSummary; omit to use the bounded project reads. */
  proofRows?: readonly ProofRow[];
  /** Test/preview override for S2 run rows; omit to use the bounded thread reads. */
  runRows?: readonly ActivityRunRow[];
}

function readHashTaskId(): string | null {
  if (typeof window === "undefined") return null;
  const qIndex = window.location.hash.indexOf("?");
  if (qIndex < 0) return null;
  const trimmed = new URLSearchParams(window.location.hash.slice(qIndex + 1)).get("task")?.trim() ?? "";
  return trimmed || null;
}

type ActivityViewFilter = ActivityFilter | "watches";

function buildActivityHash(nextFilter: ActivityViewFilter, taskId: string | null): string {
  const old = new URLSearchParams(window.location.hash.split("?")[1]);
  const repo = old.get("project") ?? old.get("repo") ?? undefined;
  const goal = old.get("goal")?.trim() || undefined;
  return routeHref({
    name: "crew", tab: "activity", repo, goal, task: taskId ?? undefined,
    filter: nextFilter === "reviewer" || nextFilter === "watches" ? nextFilter : undefined,
  });
}

function OwnFlowCrewsActivity(props: Omit<CrewActivityTabProps, "flowCrews">): JSX.Element {
  const flowCrews = useFlowCrews();
  return <CrewActivityWithData {...props} flowCrews={flowCrews} />;
}

export function CrewActivityTab(props: CrewActivityTabProps): JSX.Element {
  return props.flowCrews === undefined ? (
    <OwnFlowCrewsActivity {...props} />
  ) : (
    <CrewActivityWithData {...props} flowCrews={props.flowCrews} />
  );
}

function CrewActivityWithData(
  props: Omit<CrewActivityTabProps, "flowCrews"> & {
    flowCrews: ReturnType<typeof useFlowCrews>;
  },
): JSX.Element {
  const [internalBg, setInternalBg] = useState<BackgroundRead | null>(null);
  const [internalBgError, setInternalBgError] = useState<ApiFailure | null>(null);
  const bgRead = props.bgRead !== undefined ? props.bgRead : internalBg;
  const bgError = props.bgError !== undefined ? props.bgError : internalBgError;
  return props.activityData ? (
    <CrewActivityContent
      {...props}
      bgRead={bgRead}
      bgError={bgError}
      activityData={props.activityData}
      renderBgReader={props.bgRead === undefined && Boolean(props.project?.is_git)}
      onInternalBg={setInternalBg}
      onInternalBgError={setInternalBgError}
    />
  ) : (
    <OwnActivityDataWrapper
      {...props}
      bgRead={bgRead}
      bgError={bgError}
      renderBgReader={props.bgRead === undefined && Boolean(props.project?.is_git)}
      onInternalBg={setInternalBg}
      onInternalBgError={setInternalBgError}
    />
  );
}

function OwnActivityDataWrapper(
  props: Omit<CrewActivityTabProps, "flowCrews" | "activityData"> & {
    flowCrews: ReturnType<typeof useFlowCrews>;
    bgRead: BackgroundRead | null;
    bgError: ApiFailure | null;
    renderBgReader: boolean;
    onInternalBg(data: BackgroundRead | null): void;
    onInternalBgError(err: ApiFailure | null): void;
  },
): JSX.Element {
  const activityData = useCrewActivityData(props.project, props.flowCrews, props.bgRead);
  return <CrewActivityContent {...props} activityData={activityData} />;
}

function EvidenceButton({ bot }: { bot: ActivityBot }) {
  return (
    <Button small tone="quiet" aria-label={`Open evidence for ${bot.name}`} onClick={() => {
      useBotSessionFocus.getState().focus({
        id: bot.id, role: bot.botRole, ...(bot.faceStyle ? { faceStyle: bot.faceStyle } : {}), name: bot.name, label: bot.name, threadId: bot.threadId,
        parentThreadId: bot.threadId, workerThreadId: bot.workerThreadId,
      });
      navigate({ name: "thread", id: bot.threadId });
    }}>Open evidence</Button>
  );
}

/**
 * One quiet failure settle when an Activity row carrying a specific error first appears in this
 * mounted view. First sample, hidden panes, remounts and repeated polls never replay it; quota
 * notices keep their own reason so a quota followed by another failure is a distinct event.
 */
function useActivityFailureReactions(items: readonly ActivityItem[]): Record<string, BotReaction> {
  const seen = useRef(new Set<string>());
  const initialized = useRef(false);
  const [reactions, setReactions] = useState<Record<string, BotReaction>>({});
  useEffect(() => {
    const failures = items.flatMap((item) => {
      if (!item.errorMessage) return [];
      const phase = usageLimitCopy(item.errorMessage) ? "quota" : "failure";
      return [{ key: JSON.stringify([item.id, item.taskId ?? "", phase]), item, phase }];
    });
    const remember = () => { for (const failure of failures) seen.current.add(failure.key); };
    if (document.visibilityState === "hidden" || !initialized.current) {
      initialized.current = true;
      remember();
      setReactions((previous) => (Object.keys(previous).length ? {} : previous));
      return;
    }
    const arrivals: Record<string, BotReaction> = {};
    for (const failure of failures) {
      if (seen.current.has(failure.key)) continue;
      arrivals[failure.item.id] = {
        kind: "failure",
        id: JSON.stringify(["activity-failure", failure.item.id, failure.item.taskId ?? ""]),
        attempt: failure.item.taskId ?? failure.item.threadId ?? undefined,
        phase: failure.phase,
      };
    }
    remember();
    setReactions(arrivals);
  }, [items]);
  return reactions;
}

function BotReports({ bots, error, global, projectProfile }: { bots: ActivityBot[]; error: string | null; global: CrewGlobalDefaults; projectProfile?: ProjectCrewProfile }) {
  return (
    <div className="ch-assignment-bots">
      {bots.map((bot) => {
        const avatar = resolveConfiguredBotAvatar(global, projectProfile, bot.botRole, bot.id, { face_style: bot.faceStyle, botName: bot.name });
        return (
          <div key={JSON.stringify([bot.threadId, bot.id])} className="ch-assignment-bot">
            <BotFace role={bot.botRole} faceStyle={avatar.faceStyle} shape={avatar.silhouetteShape} color={avatar.color} sunglasses={avatar.sunglasses} phaseSeed={bot.id} state={botStateForPlainStatus(bot.status)} size={24} animated={false} />
            <span className="ch-report-copy">
              <strong>{bot.name}</strong> · {PLAIN_STATUS[bot.status].label}
              {bot.summary && bot.summary !== error ? <span className="ch-bot-result">{usageLimitCopy(bot.summary) ?? bot.summary}</span> : null}
            </span>
            <EvidenceButton bot={bot} />
          </div>
        );
      })}
    </div>
  );
}

function CrewActivityContent({
  project,
  flowCrews,
  bgError,
  activityData,
  renderBgReader,
  onInternalBg,
  onInternalBgError,
  onRetryBackground,
  initialFilter,
  initialTaskId,
  proofRows: proofRowsProp,
  runRows: runRowsProp,
}: Omit<CrewActivityTabProps, "flowCrews" | "activityData"> & {
  flowCrews: ReturnType<typeof useFlowCrews>;
  bgError: ApiFailure | null;
  activityData: CrewActivityData;
  renderBgReader: boolean;
  onInternalBg(data: BackgroundRead | null): void;
  onInternalBgError(err: ApiFailure | null): void;
}): JSX.Element {
  const route = useRoute();
  const hasWatchFocus = useWatchFocus((state) => state.id !== null || state.project !== null);
  // An omitted filter on Activity explicitly means All. The legacy entry hint may
  // still say Reviewer after a local filter change replaces the current hash.
  const routeFilter: ActivityViewFilter = route.name === "crew" && route.tab === "activity"
    ? route.filter ?? "all"
    : initialFilter ?? "all";
  const remote = useConnection((state) => state.remote);
  const [filter, setFilter] = useState<ActivityViewFilter>(() => (hasWatchFocus ? "watches" : routeFilter));
  const [selectedTaskId, setSelectedTaskId] = useState<string | null>(() => initialTaskId ?? readHashTaskId());
  const [drawerTrigger, setDrawerTrigger] = useState<HTMLElement | null>(null);
  const [recordDestination, setRecordDestination] = useState<{ projectId: string; destination: RecordDestinationId } | null>(null);
  const bodyRef = useRef<HTMLDivElement>(null);
  const savedScroll = useRef(0);
  const allFilter = useRef<HTMLButtonElement>(null);
  const returning = useRef<typeof recordDestination>(null);
  const restoreOpener = (destination: RecordDestinationId, button: HTMLButtonElement) => {
    const target = returning.current;
    if (!target || target.projectId !== project?.id || target.destination !== destination) return;
    returning.current = null;
    // Receipts reload on return. Don't steal focus if the person has already moved on.
    if (document.activeElement !== allFilter.current) return;
    button.focus({ preventScroll: true });
    button.scrollIntoView?.({ block: "nearest" });
  };
  const openRecord = (destination: RecordDestinationId) => {
    if (!project) return;
    savedScroll.current = bodyRef.current?.scrollTop ?? 0;
    setRecordDestination({ projectId: project.id, destination });
  };
  const activeDestination = recordDestination && recordDestination.projectId === project?.id
    && project?.trusted && !remote && filter === "all" ? recordDestination.destination : null;
  useLayoutEffect(() => {
    const body = bodyRef.current;
    if (!body) return;
    if (activeDestination) {
      body.scrollTop = 0;
    } else if (returning.current && returning.current.projectId === project?.id && filter === "all" && project.trusted && !remote) {
      body.scrollTop = savedScroll.current;
      allFilter.current?.focus({ preventScroll: true });
    } else {
      returning.current = null;
    }
  }, [activeDestination, project?.id, project?.trusted, filter, remote]);

  useEffect(() => {
    if (recordDestination && (!project?.trusted || remote || filter !== "all" || recordDestination.projectId !== project?.id)) { setRecordDestination(null); savedScroll.current = 0; }
  }, [project?.trusted, project?.id, remote, filter, recordDestination]);

  useEffect(() => {
    setFilter(routeFilter);
  }, [routeFilter]);

  useEffect(() => {
    if (!hasWatchFocus) return;
    setFilter("watches");
    window.history.replaceState(window.history.state, "", buildActivityHash("watches", selectedTaskId));
  }, [hasWatchFocus, selectedTaskId]);

  useEffect(() => {
    if (initialTaskId !== undefined) setSelectedTaskId(initialTaskId || null);
  }, [initialTaskId]);

  const global = useCrewProfiles((state) => state.global);
  const projectProfile = useCrewProfiles((state) => (project ? state.projects[project.id] : undefined));
  const botAnimations = global.botAnimations;
  const reviewerAvatar = resolveConfiguredBotAvatar(global, projectProfile, "reviewer");
  const uiAnimations = useUi((state) => state.botAnimations);
  const ops = useWrites((state) => state.ops);
  const animated = uiAnimations && botAnimations !== "off";

  const { items, flowTasksError, reload: reloadActivity } = activityData;
  const refreshTasks = () => reloadActivity("all");
  const offline = useActivityReconnect(refreshTasks);
  const { rows: fetchedProofRows } = useProjectProofRows(
    project?.id ?? null,
    items,
    proofRowsProp === undefined && filter === "all" && Boolean(project?.id) && Boolean(project?.is_git) && !remote,
  );
  const proofRows = proofRowsProp ?? fetchedProofRows;
  const runThreadIds = useMemo(
    () => [...new Set(items.map((item) => item.threadId).filter((value): value is string => Boolean(value)))].slice(0, 4),
    [items],
  );
  const runTitles = useMemo(() => {
    const next: Record<string, string> = {};
    for (const item of items) {
      if (item.threadId && item.title && !next[item.threadId]) next[item.threadId] = item.title;
    }
    return next;
  }, [items]);
  // Subscribe so a live human stop re-renders Activity and rebuilds its run rows.
  useLiveHumanStopsRevision();
  const runLiveBotIds = liveBotIdsFromItems(items, liveHumanStopOf);
  const fetchedRunRows = useActivityRunRows(
    project?.id ?? null,
    runThreadIds,
    runTitles,
    runLiveBotIds,
    activityData.goals,
    runRowsProp === undefined && filter === "all" && Boolean(project?.id) && Boolean(project?.is_git) && !remote,
  );
  const runRows = runRowsProp ?? fetchedRunRows;
  const failureReactions = useActivityFailureReactions(items);
  const [backgroundAttempt, setBackgroundAttempt] = useState(0);
  const reviewerItems = useMemo(() => items.filter((item) => item.role === "review" || item.bots?.some((bot) => bot.role === "review")), [items]);
  const visibleItems = filter === "reviewer" ? reviewerItems : items;

  const outcomes = reviewerItems.flatMap((item) => {
    const reviewers = item.bots?.filter((bot) => bot.role === "review");
    return reviewers?.length ? reviewers.map((bot) => OUTCOME_FOR_STATUS[bot.status]) : [item.outcome];
  });
  const finishedCount = outcomes.filter((value) => value === "finished").length;
  const blockedCount = outcomes.filter((value) => value === "blocked").length;
  const attentionCount = outcomes.filter((value) => value === "attention").length;

  const flowError = flowCrews.status === "error" ? flowCrews.error : null;
  const meaningfulBgError = bgError && bgError.status !== 404 ? bgError : null;
  const loading = (flowCrews.status === "loading" || activityData.loading) && items.length === 0;
  const unavailable = activityData.unavailable + Number(!!meaningfulBgError) + Number(!!flowError);
  const retry = () => {
    reloadActivity();
    if (meaningfulBgError) {
      setBackgroundAttempt((value) => value + 1);
      onRetryBackground?.();
    }
  };
  const setupHref = routeHref({ name: "crew", tab: "setup", ...(project ? { repo: project.id } : {}) });

  const pickFilter = (next: ActivityViewFilter) => {
    setFilter(next);
    window.history.replaceState(window.history.state, "", buildActivityHash(next, selectedTaskId));
  };

  const openTaskDetail = (taskId: string, trigger: HTMLElement) => {
    setDrawerTrigger(trigger);
    setSelectedTaskId(taskId);
    window.history.replaceState(window.history.state, "", buildActivityHash(filter, taskId));
  };

  const closeTaskDetail = useCallback(() => {
    setSelectedTaskId(null);
    setDrawerTrigger(null);
    window.history.replaceState(window.history.state, "", buildActivityHash(filter, null));
  }, [filter]);

  const fallbackFocusForTask = useCallback((closedTaskId: string | null): HTMLElement | null => {
    if (closedTaskId && bodyRef.current) {
      const detailsBtn = Array.from(
        bodyRef.current.querySelectorAll<HTMLButtonElement>("button[data-task-details]"),
      ).find((button) => button.dataset.taskDetails === closedTaskId && !button.disabled);
      if (detailsBtn) return detailsBtn;
    }
    const heading = Array.from(document.querySelectorAll<HTMLElement>("[data-page-title]"))
      .find((element) => !element.closest("[inert], [hidden]"));
    return heading ?? allFilter.current;
  }, []);

  const selectedItem = selectedTaskId ? items.find((item) => item.taskId === selectedTaskId) ?? null : null;
  const partialFailure = (flowError && items.length > 0 ? flowError : null) ??
    (flowTasksError?.status === 404 ? null : flowTasksError) ?? meaningfulBgError;
  const remoteWhy = remote ? "Not available from another computer" : undefined;

  if (activeDestination && project) {
    return (
      <div className="ch-body" ref={bodyRef}>
        <RecordDestination key={`${project.id}-${activeDestination}`} projectId={project.id} destination={activeDestination} proofRows={proofRows} runRows={runRows} onBack={() => { returning.current = recordDestination; setRecordDestination(null); }} />
      </div>
    );
  }

  const requestedGoal = route.name === "crew" && route.tab === "activity" ? route.goal : undefined;
  const projectRecordsBlock = project?.trusted && filter === "all" && !remote ? (
    <ActivityRecords key={`activity-${project.id}`} projectId={project.id} onOpenDestination={openRecord} onOpenerReady={restoreOpener} />
  ) : null;
  const goalActivityBlock = filter === "all" && project ? (
    <CrewGoalActivity
      projectId={project.id}
      goals={activityData.goals}
      requested={requestedGoal}
    />
  ) : null;

  return (
    <div className="ch-body" ref={bodyRef}>
      {renderBgReader && project ? (
        <BackgroundActivityReader key={backgroundAttempt} projectId={project.id} onData={onInternalBg} onError={onInternalBgError} />
      ) : null}

      {unavailable > 0 || activityData.truncated ? (
        <div className="ch-activity-coverage" role="status">
          <div>
            {unavailable > 0 ? (
              <strong>Recent activity · {unavailable} {unavailable === 1 ? "source" : "sources"} unavailable</strong>
            ) : null}
            {activityData.truncated ? <p>Some older tasks are outside the available history.</p> : null}
          </div>
          {unavailable > 0 && !partialFailure && !(flowError && !items.length) ? <Button small tone="quiet" onClick={retry}>Retry</Button> : null}
        </div>
      ) : null}
      <div className="ch-filter-bar" role="group" aria-label="Filter activity">
        <button ref={allFilter} type="button" className="ch-filter-pill" aria-pressed={filter === "all"} onClick={() => pickFilter("all")}>All</button>
        <button type="button" className="ch-filter-pill" aria-pressed={filter === "reviewer"} onClick={() => pickFilter("reviewer")}>Reviewer</button>
        <button type="button" className="ch-filter-pill" aria-pressed={filter === "watches"} onClick={() => pickFilter("watches")}>Watches</button>
      </div>

      {filter === "watches" ? <BackgroundTab /> : null}
      {filter === "watches" ? null : <>

      {requestedGoal ? goalActivityBlock : projectRecordsBlock}
      {project?.is_git && filter === "all" && !remote && <StepWatchHistory key={`steps-${project.id}`} project={project.id} />}
      {filter === "all" && !remote ? <ActivityProofRows rows={proofRows} /> : null}
      {filter === "all" && !remote && project ? <ActivityRunRows rows={runRows} /> : null}
      {requestedGoal ? projectRecordsBlock : goalActivityBlock}

      {filter === "reviewer" || finishedCount + blockedCount + attentionCount > 0 ? (
        <section className="ch-reviewer-ledger" aria-label="Reviewer ledger">
          <div className="ch-ledger-head">
            <BotFace role="reviewer" faceStyle={reviewerAvatar.faceStyle} shape={reviewerAvatar.silhouetteShape} color={reviewerAvatar.color} sunglasses={reviewerAvatar.sunglasses} phaseSeed="reviewer" state={attentionCount > 0 ? "waiting" : "idle"} size={24} halo animated={animated} />
            <strong>Reviewer ledger</strong>
          </div>
          <div className="ch-ledger-counts">
            <span className="ch-ledger-stat ch-ledger-tone-ok">Finished {finishedCount}</span>
            <span className="ch-ledger-stat ch-ledger-tone-no">Blocked {blockedCount}</span>
            <span className="ch-ledger-stat ch-ledger-tone-am">Needs attention {attentionCount}</span>
          </div>
        </section>
      ) : null}

      {project?.is_git && (filter === "all" || filter === "reviewer") ? (
        <SemReviewCertificate
          projectId={project.id}
          icon={<BotFace role="reviewer" faceStyle={reviewerAvatar.faceStyle} shape={reviewerAvatar.silhouetteShape} color={reviewerAvatar.color} sunglasses={reviewerAvatar.sunglasses} phaseSeed="reviewer" size={24} halo animated={animated} />}
        />
      ) : null}

      {partialFailure ? (
        <div className="ch-partial-error" role="alert">
          <span>{partialFailure.message}</span>
          <Button tone="quiet" small onClick={retry}>Try again</Button>
        </div>
      ) : null}

      {flowError && items.length === 0 ? (
        <ErrorState title="Can’t read crew activity" failure={flowError} onRetry={retry} />
      ) : loading ? (
        <Loading label="Reading crew activity" rows={3} />
      ) : !visibleItems.length && (unavailable || activityData.hasMore || activityData.truncated) ? (
        <Empty title={filter === "reviewer" ? "No Reviewer runs in loaded activity" : "No assignments in loaded activity"} />
      ) : visibleItems.length === 0 ? (
        <Empty title={filter === "reviewer" ? "No Reviewer runs yet" : "No delegated runs yet"}>
          <p>{filter === "reviewer" ? "Review gate outcomes and Reviewer bot checks will appear here." : "Active and recent bot tasks and background runs will appear here."}</p>
        </Empty>
      ) : (
        <div className="ch-pv-list" role="list" aria-label="Crew activity">
          {visibleItems.map((item) => {
            const op = item.taskId ? visibleTaskWrite(ops[item.taskId], item.staleTask ? undefined : item.taskState) : undefined;
            const busy = op?.phase === "busy";
            const stopReason = remoteWhy ?? (offline ? "Reconnect to continue" : item.staleTask ? "Refresh task status before stopping" : undefined);
            const single = item.bots?.length === 1 ? item.bots[0] : undefined;
            const summary = single?.summary;
            const quota = item.errorMessage && usageLimitCopy(item.errorMessage);
            const canOpen = Boolean(item.threadId || item.taskId);
            const itemAvatar = resolveConfiguredBotAvatar(global, projectProfile, item.botRole, item.bots?.[0]?.id, { face_style: item.faceStyle, botName: item.botName });
            return (
              <article key={item.id} className="ch-pv-row" role="listitem">
                <BotFace role={item.botRole} faceStyle={itemAvatar.faceStyle} shape={itemAvatar.silhouetteShape} color={itemAvatar.color} sunglasses={itemAvatar.sunglasses} phaseSeed={item.bots?.[0]?.id ?? item.botName} state={item.botState} size={28} halo
                  animated={animated && (item.active || Boolean(failureReactions[item.id]))} reaction={failureReactions[item.id]} />
                <div className="ch-pv-main">
                  <div className="ch-pv-title">
                    {canOpen ? (
                      <button
                        type="button"
                        className="ch-pv-row-btn"
                        onClick={(event) => {
                          if (item.threadId) navigate({ name: "thread", id: item.threadId });
                          else if (item.taskId) openTaskDetail(item.taskId, event.currentTarget);
                        }}
                      >
                        {item.title}
                      </button>
                    ) : (
                      <b>{item.title}</b>
                    )}
                    <span className="ch-pv-role">{item.botName}</span>
                    <span className="ch-status-pill" data-tone={item.plainStatus}>{item.statusLabel}</span>
                  </div>
                  <span className="ch-pv-meta">{item.meta}</span>
                  {!single && item.bots?.length ? <BotReports bots={item.bots} error={item.errorMessage} global={global} projectProfile={projectProfile} /> : null}
                  {summary && summary !== item.errorMessage && summary !== item.statusLabel && summary !== item.meta
                    ? <span className="ch-bot-result">{usageLimitCopy(summary) ?? summary}</span> : null}
                  {item.errorMessage ? (() => {
                    const fixLabel = quota ? "Change model" : item.role === "review" && /Reviewer model/i.test(item.errorMessage) ? "Fix Reviewer model" : "Team setup";
                    return (
                      <div className="ch-pv-error" role="alert">
                        <span>{quota ?? item.errorMessage}</span>
                        <a className="ch-fix-link" href={setupHref} aria-label={`${fixLabel}: ${item.title}`}>
                          {fixLabel}
                        </a>
                      </div>
                    );
                  })() : null}
                  {op?.phase === "failed" ? <p className="ch-error" role="alert">{op.message}</p> : null}
                </div>
                <div className="ch-pv-actions">
                  {single && <EvidenceButton bot={single} />}
                  <RunDiagramAction item={item} projectId={project?.trusted && !remote && flowCrews.status === "ready"
                    && flowCrews.data.some((crew) => crew.id === item.flowCrewId)
                    ? project.id : undefined} />
                  {item.threadId && !single ? (
                    <Button tone="quiet" small aria-label={`Open thread: ${item.title}`} onClick={() => navigate({ name: "thread", id: item.threadId! })}>Open thread</Button>
                  ) : null}
                  {item.taskId ? (
                    <Button tone="quiet" small data-task-details={item.taskId} aria-label={`Details: ${item.title}`} onClick={(event) => openTaskDetail(item.taskId!, event.currentTarget)}>Details</Button>
                  ) : null}
                  {item.active && item.taskId ? (
                    <Button tone="danger" small aria-label={`Stop: ${item.title}`} disabled={busy || !!stopReason} title={stopReason} aria-description={stopReason} onClick={() => void runWrite("cancel", item.taskId!, "", refreshTasks)}>Stop</Button>
                  ) : null}
                </div>
              </article>
            );
          })}
        </div>
      )}

      {activityData.hasMore ? (
        <Button small tone="quiet" disabled={activityData.loading} onClick={activityData.loadOlder}>Load older</Button>
      ) : null}
      <CrewTaskDetailDrawer
        taskId={selectedTaskId}
        projectId={project?.id ?? null}
        threadId={selectedItem?.threadId ?? null}
        botRole={selectedItem?.botRole}
        botFaceStyle={selectedItem?.faceStyle}
        botName={selectedItem?.botName}
        triggerEl={drawerTrigger}
        fallbackFocus={fallbackFocusForTask}
        onClose={closeTaskDetail}
        onReload={refreshTasks}
      />
      </>}
    </div>
  );
}
