import { useCallback, useEffect, useMemo, useState, type JSX } from "react";
import { ApiFailure } from "../../../api/client";
import type { Project } from "../../../api/types";
import type { BackgroundRun } from "../../../generated/BackgroundRun";
import type { BackgroundStopReason } from "../../../generated/BackgroundStopReason";
import type { CrewBotRole } from "../../../generated/CrewBotRole";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import type { FlowCrewRow } from "../../../generated/FlowCrewRow";
import type { FlowTaskRow } from "../../../generated/FlowTaskRow";
import { toFailure } from "../../../lib/useAsync";
import { useConnection } from "../../../product/state/connection";
import { navigate, routeHref, useRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Empty, ErrorState, Loading } from "../../../product/ui/states";
import { Button } from "../../../ui/controls";
import type { BackgroundRead } from "../autopilot/approvals/backgroundModel";
import { useBackground } from "../autopilot/approvals/useBackground";
import { BotFace, readCrewThreadBotsSafe, type BotRole as CanonicalBotRole, type BotState } from "../bot-faces";
import { flowApi } from "../flow/live/api";
import { when } from "../flow/live/model";
import { useFlowCrews } from "../flow/live/useFlow";
import { runWrite, useWrites } from "../writes/store";
import { CrewTaskDetailDrawer } from "./CrewTaskDetailDrawer";
import { toCanonicalBotRole, type HomeBotRole as BotRole } from "./botRole";
import {
  PLAIN_STATUS, botStateForPlainStatus, formatScrubbedError, friendlyBotName, friendlyTaskTitle, type PlainStatusKey,
} from "./crewFormat";
import { useCrewProfiles } from "./crewProfileStore";

export type ActivityFilter = "all" | "reviewer";
export type ActivityOutcome = "running" | "passed" | "blocked" | "attention";

export interface BuildActivityOptions {
  flowTasksByCrew?: Record<string, readonly FlowTaskRow[]>;
  threadBots?: Record<string, readonly DelegatedBotSummary[]>;
  threadTitles?: Record<string, string>;
}

export interface ActivityItem {
  id: string;
  taskId: string | null;
  threadId: string | null;
  role: BotRole;
  botRole: CanonicalBotRole;
  roleLabel: string;
  botName: string;
  title: string;
  meta: string;
  plainStatus: PlainStatusKey;
  statusLabel: string;
  botState: BotState;
  active: boolean;
  outcome: ActivityOutcome;
  errorMessage: string | null;
}

const STOP_REASON_COPY: Record<BackgroundStopReason, string> = {
  budget: "Stopped at run budget.",
  repeated_failure: "Stopped after repeated failures.",
  engine_error: "Reviewer engine stopped with an error.",
  disabled: "Turned off.",
};

const NOT_STARTED_COPY: Record<string, string> = {
  disk_low: "Not started: not enough free disk space.",
  no_engine: "Not started: no Reviewer engine configured.",
  folder_untrusted: "Not started: project folder is not trusted.",
};

const OUTCOME_FOR_STATUS: Record<PlainStatusKey, ActivityOutcome> = {
  working: "running",
  waiting: "attention",
  done: "passed",
  failed: "blocked",
};

const HOME_ROLE_FROM_CREW_BOT: Partial<Record<CrewBotRole, BotRole>> = {
  reviewer: "review",
  researcher: "research",
  architect: "chief",
};

const CANONICAL_FROM_CREW_BOT: Partial<Record<CrewBotRole, CanonicalBotRole>> = {
  architect: "chief_of_staff",
  tester: "qa",
};

const BOT_SESSION_STATUS: Record<DelegatedBotSummary["state"], PlainStatusKey> = {
  executing: "working",
  acquiring: "working",
  compacting: "working",
  queued: "working",
  paused: "waiting",
  retired: "done",
  dormant: "done",
};

function runErrorMessage(run: BackgroundRun): string | null {
  const scrubbed = run.review_reason?.trim();
  if (scrubbed) return scrubbed;
  if (run.stop_reason) return STOP_REASON_COPY[run.stop_reason];
  if (run.reason_code && Object.hasOwn(NOT_STARTED_COPY, run.reason_code)) return NOT_STARTED_COPY[run.reason_code]!;
  return run.state === "stopped" ? "Reviewer run failed to complete." : null;
}

function roleForFlowTask(task: FlowTaskRow): BotRole {
  const kind = task.kind.toLowerCase();
  if (kind.includes("review")) return "review";
  if (kind.includes("research")) return "research";
  if (kind.includes("chief") || kind.includes("plan")) return "chief";
  const hasReviewSignal = task.cells.some(
    (c) => (c.stage === "code" || c.stage === "security" || c.stage === "finding") && (c.state === "running" || c.state === "failed" || c.state === "needs_you"),
  );
  return hasReviewSignal ? "review" : "build";
}

function statusForFlowTask(task: FlowTaskRow): PlainStatusKey {
  if (task.state === "failed" || task.state === "stopped" || task.could_not_start) return "failed";
  if (task.state === "needs_person" || task.cells.some((c) => c.state === "needs_you" || c.state === "review_waiting")) return "waiting";
  return task.state === "passed" || task.state === "cancelled" ? "done" : "working";
}

export function buildActivityItems(
  flowCrews: readonly FlowCrewRow[] | null | undefined,
  bgRead: BackgroundRead | null | undefined,
  opts?: BuildActivityOptions,
): ActivityItem[] {
  const items: ActivityItem[] = [];
  const taskThreadMap = new Map<string, string>();
  const seenTaskIds = new Set<string>();

  for (const [threadId, bots] of Object.entries(opts?.threadBots ?? {})) {
    for (const bot of bots) {
      if (bot.active_task_id) taskThreadMap.set(bot.active_task_id, threadId);
    }
  }

  for (const crew of flowCrews ?? []) {
    const crewTasks = opts?.flowTasksByCrew?.[crew.id];
    if (crewTasks && crewTasks.length > 0) {
      for (const task of crewTasks) {
        if (seenTaskIds.has(task.id)) continue;
        seenTaskIds.add(task.id);
        const plainStatus = statusForFlowTask(task);
        const role = roleForFlowTask(task);
        const botRole = toCanonicalBotRole(role);
        const botName = friendlyBotName(task.owner, botRole);
        const active = !["passed", "stopped", "cancelled"].includes(task.state);
        const errorMessage = task.stop_detail === "worker_stopped_twice"
          ? "Worker stopped again after resuming once."
          : task.could_not_start
            ? "Task could not start on the configured engine."
            : null;
        items.push({
          id: `task:${task.id}`,
          taskId: task.id,
          threadId: taskThreadMap.get(task.id) ?? null,
          role,
          botRole,
          roleLabel: botName,
          botName,
          title: friendlyTaskTitle(task.name, "Team task"),
          meta: [task.engine, task.round > 1 ? `Round ${task.round}` : null, when(task.updated_at)].filter(Boolean).join(" · "),
          plainStatus,
          statusLabel: PLAIN_STATUS[plainStatus].label,
          botState: botStateForPlainStatus(plainStatus),
          active,
          outcome: OUTCOME_FOR_STATUS[plainStatus],
          errorMessage,
        });
      }
      continue;
    }

    const active = crew.tasks > crew.finished;
    const plainStatus: PlainStatusKey = active ? "working" : "done";
    const role: BotRole = active ? "build" : "review";
    const botRole = toCanonicalBotRole(role);
    const botName = friendlyBotName(null, botRole);
    items.push({
      id: `flow:${crew.id}`,
      taskId: null,
      threadId: null,
      role,
      botRole,
      roleLabel: botName,
      botName,
      title: friendlyTaskTitle(crew.label, active ? "Active team run" : "Completed team run"),
      meta: `${crew.tasks} ${crew.tasks === 1 ? "task" : "tasks"} · ${crew.finished} finished · ${when(crew.updated_at)}`,
      plainStatus,
      statusLabel: PLAIN_STATUS[plainStatus].label,
      botState: botStateForPlainStatus(plainStatus),
      active,
      outcome: active ? "running" : "passed",
      errorMessage: null,
    });
  }

  if (bgRead) {
    const crewMap = new Map(bgRead.crews.map((crew) => [crew.id, crew]));
    for (const [crewId, runs] of Object.entries(bgRead.runs)) {
      const crew = crewMap.get(crewId);
      for (const run of runs) {
        const running = run.state === "running";
        const waiting = run.state === "needs_review";
        const stopped = run.state === "stopped";
        const plainStatus: PlainStatusKey = running ? "working" : waiting ? "waiting" : stopped ? "failed" : "done";
        const role: BotRole = running ? "build" : "review";
        const botRole = toCanonicalBotRole(role);
        const botName = friendlyBotName(null, botRole);
        const errorMessage = stopped || run.stop_reason === "engine_error" ? formatScrubbedError(runErrorMessage(run)) : null;
        const outcome: ActivityOutcome = running
          ? "running"
          : waiting
            ? "attention"
            : run.stop_reason === "engine_error" || run.reason_code === "no_engine"
              ? "attention"
              : "blocked";
        items.push({
          id: `bg:${run.id}`,
          taskId: run.task_id ?? null,
          threadId: null,
          role,
          botRole,
          roleLabel: botName,
          botName,
          title: friendlyTaskTitle(crew?.name ?? run.id, "Background review"),
          meta: `${run.turns_spent} turns · ${run.minutes_spent} min · ${when(run.started_at)}`,
          plainStatus,
          statusLabel: PLAIN_STATUS[plainStatus].label,
          botState: botStateForPlainStatus(plainStatus),
          active: running,
          outcome,
          errorMessage,
        });
      }
    }
  }

  for (const [threadId, bots] of Object.entries(opts?.threadBots ?? {})) {
    const threadTitle = opts?.threadTitles?.[threadId];
    for (const bot of bots) {
      if (bot.active_task_id && seenTaskIds.has(bot.active_task_id)) continue;
      if (bot.state === "dormant" && !bot.active_task_id && bot.queue_depth === 0) continue;
      const plainStatus = BOT_SESSION_STATUS[bot.state];
      const role = HOME_ROLE_FROM_CREW_BOT[bot.role] ?? "build";
      const botRole = CANONICAL_FROM_CREW_BOT[bot.role] ?? (bot.role as CanonicalBotRole);
      const botName = friendlyBotName(bot.bot_name, botRole);
      const statusText = friendlyTaskTitle(bot.status_label, "");
      const meta = [statusText, bot.queue_depth > 0 ? `${bot.queue_depth} queued` : null].filter(Boolean).join(" · ") || "Thread session";
      items.push({
        id: `bot:${threadId}:${bot.bot_id}`,
        taskId: bot.active_task_id ?? null,
        threadId,
        role,
        botRole,
        roleLabel: botName,
        botName,
        title: friendlyTaskTitle(threadTitle, statusText || `${botName} session`),
        meta,
        plainStatus,
        statusLabel: PLAIN_STATUS[plainStatus].label,
        botState: botStateForPlainStatus(plainStatus),
        active: plainStatus === "working",
        outcome: OUTCOME_FOR_STATUS[plainStatus],
        errorMessage: null,
      });
    }
  }

  return items;
}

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
  initialFilter?: ActivityFilter;
  initialTaskId?: string;
}

function readHashTaskId(): string | null {
  if (typeof window === "undefined") return null;
  const qIndex = window.location.hash.indexOf("?");
  if (qIndex < 0) return null;
  const trimmed = new URLSearchParams(window.location.hash.slice(qIndex + 1)).get("task")?.trim() ?? "";
  return trimmed || null;
}

function buildActivityHash(nextFilter: ActivityFilter, taskId: string | null): string {
  const params = new URLSearchParams();
  if (nextFilter === "reviewer") params.set("filter", "reviewer");
  if (taskId) params.set("task", taskId);
  const qs = params.toString();
  return qs ? `#/crew/activity?${qs}` : "#/crew/activity";
}

function OwnFlowCrewsActivity(props: Omit<CrewActivityTabProps, "flowCrews">): JSX.Element {
  const flowCrews = useFlowCrews();
  return <CrewActivityContent {...props} flowCrews={flowCrews} />;
}

export function CrewActivityTab(props: CrewActivityTabProps): JSX.Element {
  return props.flowCrews === undefined ? <OwnFlowCrewsActivity {...props} /> : <CrewActivityContent {...props} flowCrews={props.flowCrews} />;
}

function CrewActivityContent({
  project,
  flowCrews,
  bgRead: providedBgRead,
  bgError: providedBgError,
  initialFilter,
  initialTaskId,
}: Omit<CrewActivityTabProps, "flowCrews"> & {
  flowCrews: ReturnType<typeof useFlowCrews>;
}): JSX.Element {
  const route = useRoute();
  const routeFilter: ActivityFilter = route.name === "crew" && route.tab === "activity" && route.filter === "reviewer" ? "reviewer" : "all";
  const [filter, setFilter] = useState<ActivityFilter>(initialFilter ?? routeFilter);
  const [selectedTaskId, setSelectedTaskId] = useState<string | null>(() => initialTaskId ?? readHashTaskId());
  const [drawerTrigger, setDrawerTrigger] = useState<HTMLElement | null>(null);

  useEffect(() => {
    setFilter(initialFilter !== undefined ? initialFilter : routeFilter);
  }, [initialFilter, routeFilter]);

  useEffect(() => {
    if (initialTaskId !== undefined) setSelectedTaskId(initialTaskId || null);
  }, [initialTaskId]);

  const [internalBg, setInternalBg] = useState<BackgroundRead | null>(null);
  const [internalBgError, setInternalBgError] = useState<ApiFailure | null>(null);
  const bgRead = providedBgRead !== undefined ? providedBgRead : internalBg;
  const bgError = providedBgError !== undefined ? providedBgError : internalBgError;

  const [flowTasksByCrew, setFlowTasksByCrew] = useState<Record<string, FlowTaskRow[]>>({});
  const [flowTasksError, setFlowTasksError] = useState<ApiFailure | null>(null);
  const [threadBots, setThreadBots] = useState<Record<string, DelegatedBotSummary[]>>({});
  const [reloadTick, setReloadTick] = useState(0);

  const crewPreview = useConnection((state) => state.crewPreview);
  const remote = useConnection((state) => state.remote);
  const threadsMap = useWorkspace((state) => state.threads);

  const recentParentThreads = useMemo(() => {
    if (!project) return [];
    return Object.values(threadsMap)
      .filter((t) => t.project_id === project.id && !t.scratch && !t.lifecycle?.archived_at && !t.lifecycle?.parent_thread_id)
      .sort((a, b) => (Date.parse(b.updated_at || b.created_at) || 0) - (Date.parse(a.updated_at || a.created_at) || 0))
      .slice(0, 8);
  }, [project, threadsMap]);

  const threadTitles = useMemo(
    () => Object.fromEntries(recentParentThreads.map((t) => [t.id, t.title])),
    [recentParentThreads],
  );

  const crewSyncKey = useMemo(
    () => (flowCrews.data ?? []).slice(0, 6).map((c) => `${c.id}:${c.tasks}:${c.finished}:${c.updated_at}`).join(","),
    [flowCrews.data],
  );

  useEffect(() => {
    const crews = (flowCrews.data ?? []).slice(0, 6);
    setFlowTasksError(null);
    if (crews.length === 0) {
      setFlowTasksByCrew({});
      return;
    }
    const controller = new AbortController();
    void (async () => {
      const next: Record<string, FlowTaskRow[]> = {};
      let firstError: ApiFailure | null = null;
      await Promise.all(
        crews.map(async (crew) => {
          try {
            const page = await flowApi.tasks({ crew: crew.id, filter: "all", q: "", engine: null, offset: 0 }, controller.signal);
            if (!controller.signal.aborted) next[crew.id] = page.tasks;
          } catch (error) {
            if (controller.signal.aborted) return;
            if (error instanceof ApiFailure && (error.status === 404 || error.code === "not_found")) return;
            firstError ??= toFailure(error);
          }
        }),
      );
      if (!controller.signal.aborted) {
        setFlowTasksByCrew(next);
        setFlowTasksError(firstError);
      }
    })();
    return () => controller.abort();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [crewSyncKey, reloadTick]);

  const parentThreadKey = useMemo(
    () => recentParentThreads.map((t) => `${t.id}:${t.updated_at}`).join(","),
    [recentParentThreads],
  );

  useEffect(() => {
    if (!crewPreview || recentParentThreads.length === 0) {
      setThreadBots({});
      return;
    }
    const controller = new AbortController();
    void (async () => {
      const next: Record<string, DelegatedBotSummary[]> = {};
      for (const thread of recentParentThreads) {
        if (controller.signal.aborted) return;
        const result = await readCrewThreadBotsSafe(thread.id, controller.signal);
        if (controller.signal.aborted) return;
        if (result.status === "not_found") break;
        if (result.status === "ok") next[thread.id] = result.data.bots;
      }
      if (!controller.signal.aborted) setThreadBots(next);
    })();
    return () => controller.abort();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [crewPreview, parentThreadKey, reloadTick]);

  const botAnimations = useCrewProfiles((state) => state.global.botAnimations);
  const uiAnimations = useUi((state) => state.botAnimations);
  const ops = useWrites((state) => state.ops);
  const animated = uiAnimations && botAnimations !== "off";

  const items = useMemo(
    () => buildActivityItems(flowCrews.data, bgRead, { flowTasksByCrew, threadBots, threadTitles }),
    [flowCrews.data, bgRead, flowTasksByCrew, threadBots, threadTitles],
  );
  const reviewerItems = useMemo(() => items.filter((item) => item.role === "review"), [items]);
  const visibleItems = filter === "reviewer" ? reviewerItems : items;

  const passedCount = reviewerItems.filter((item) => item.outcome === "passed").length;
  const blockedCount = reviewerItems.filter((item) => item.outcome === "blocked").length;
  const attentionCount = reviewerItems.filter((item) => item.outcome === "attention").length;

  const flowError = flowCrews.status === "error" ? flowCrews.error : null;
  const meaningfulBgError = bgError && bgError.status !== 404 ? bgError : null;
  const loading = flowCrews.status === "loading" && items.length === 0;
  const setupHref = routeHref({ name: "crew", tab: "setup", ...(project ? { repo: project.id } : {}) });

  const reloadActivity = useCallback(() => {
    setFlowTasksError(null);
    setReloadTick((tick) => tick + 1);
    void flowCrews.reload();
  }, [flowCrews]);

  const pickFilter = (next: ActivityFilter) => {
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

  const selectedItem = selectedTaskId ? items.find((item) => item.taskId === selectedTaskId) ?? null : null;
  const partialFailure = (flowError && items.length > 0 ? flowError : null) ?? flowTasksError ?? meaningfulBgError;
  const remoteWhy = remote ? "Not available from another computer" : undefined;

  return (
    <div className="ch-body">
      {providedBgRead === undefined && project?.is_git ? (
        <BackgroundActivityReader projectId={project.id} onData={setInternalBg} onError={setInternalBgError} />
      ) : null}

      <div className="ch-filter-bar" role="group" aria-label="Filter activity">
        <button type="button" className="ch-filter-pill" aria-pressed={filter === "all"} onClick={() => pickFilter("all")}>All</button>
        <button type="button" className="ch-filter-pill" aria-pressed={filter === "reviewer"} onClick={() => pickFilter("reviewer")}>Reviewer</button>
      </div>

      <section className="ch-reviewer-ledger" aria-label="Reviewer ledger">
        <div className="ch-ledger-head">
          <BotFace role="reviewer" state={attentionCount > 0 ? "waiting" : "idle"} size={24} halo animated={animated} />
          <strong>Reviewer ledger</strong>
        </div>
        <div className="ch-ledger-counts">
          <span className="ch-ledger-stat ch-ledger-tone-ok">Passed {passedCount}</span>
          <span className="ch-ledger-stat ch-ledger-tone-no">Blocked {blockedCount}</span>
          <span className="ch-ledger-stat ch-ledger-tone-am">Needs attention {attentionCount}</span>
        </div>
      </section>

      {partialFailure ? (
        <div className="ch-partial-error" role="alert">
          <span>{partialFailure.message}</span>
          <Button tone="quiet" small onClick={reloadActivity}>Try again</Button>
        </div>
      ) : null}

      {flowError && items.length === 0 ? (
        <ErrorState title="Can’t read crew activity" failure={flowError} onRetry={reloadActivity} />
      ) : loading ? (
        <Loading label="Reading crew activity" rows={3} />
      ) : visibleItems.length === 0 ? (
        <Empty title={filter === "reviewer" ? "No Reviewer runs yet" : "No delegated runs yet"}>
          <p>{filter === "reviewer" ? "Review gate outcomes and Reviewer bot checks will appear here." : "Active and recent bot tasks and background runs will appear here."}</p>
        </Empty>
      ) : (
        <div className="ch-pv-list" role="list" aria-label="Crew activity">
          {visibleItems.map((item) => {
            const op = item.taskId ? ops[item.taskId] : undefined;
            const busy = op?.phase === "busy";
            const canOpen = Boolean(item.threadId || item.taskId);
            return (
              <article key={item.id} className="ch-pv-row" role="listitem">
                <BotFace role={item.botRole} state={botStateForPlainStatus(item.plainStatus)} size={28} halo animated={animated} />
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
                  {item.errorMessage ? (
                    <div className="ch-pv-error" role="alert">
                      <span>{item.errorMessage}</span>
                      <a className="ch-fix-link" href={setupHref}>Fix Reviewer model</a>
                    </div>
                  ) : null}
                  {op?.phase === "failed" ? <p className="ch-error" role="alert">{op.message}</p> : null}
                </div>
                <div className="ch-pv-actions">
                  {item.threadId ? (
                    <Button tone="quiet" small onClick={() => navigate({ name: "thread", id: item.threadId! })}>Open thread</Button>
                  ) : item.taskId ? (
                    <Button tone="quiet" small onClick={(event) => openTaskDetail(item.taskId!, event.currentTarget)}>Details</Button>
                  ) : null}
                  {item.active && item.taskId ? (
                    <Button tone="quiet" small disabled={busy || remote} title={remoteWhy} aria-description={remoteWhy} onClick={() => void runWrite("cancel", item.taskId!, "", reloadActivity)}>Stop</Button>
                  ) : null}
                </div>
              </article>
            );
          })}
        </div>
      )}

      <CrewTaskDetailDrawer
        taskId={selectedTaskId}
        projectId={project?.id ?? null}
        threadId={selectedItem?.threadId ?? null}
        botRole={selectedItem?.botRole}
        botName={selectedItem?.botName}
        triggerEl={drawerTrigger}
        onClose={closeTaskDetail}
        onReload={reloadActivity}
      />
    </div>
  );
}
