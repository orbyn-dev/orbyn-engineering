import { CircleCheck, Target } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { LocalServer, QueuedMessage, Thread } from "../../../api/types";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import { relativeTime } from "../../../lib/format";
import { toFailure } from "../../../lib/useAsync";
import { runStateLabels } from "../../../product/runs/stateLabels";
import { useFocusView } from "../../../product/shell/focusView";
import { navigate } from "../../../product/state/route";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { SESSION_TAB, useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { liveRunTools } from "../../../product/timeline/liveRunTools";
import { Button } from "../../../ui/controls";
import { ConfirmDialog, Dialog } from "../../../ui/Dialog";
import { openActivityDetails } from "../../panels";
import { useThreadPullEntry } from "../../pulls";
import { resolveWorker } from "../background/workerNavigation";
import { BackgroundWorkStrip } from "../background/BackgroundWorkStrip";
import { buildBackgroundWorkSummary, type BackgroundWorkItem } from "../background/backgroundWorkModel";
import { ChiefLiveStatus } from "../crew/chiefComms/ChiefLiveStatus";
import { Working } from "../timeline/items";
import { threadRunState } from "../../workspace";
import { ApiFailure, api, listThreadServers } from "../api";

type QueuedGoalAction = { kind: "set"; objective: string } | { kind: "clear" | "pause" | "resume" };

/** Parses `/goal ...` queued prompts with the same boundary rules as `RunKind::parse`. */
export function parseQueuedGoalCommand(prompt: string): QueuedGoalAction | null {
  const text = prompt.trim();
  if (!text.startsWith("/goal ")) return null;
  const rest = text.slice("/goal ".length).trim();
  if (!rest) return null;
  if (rest === "clear" || rest === "pause" || rest === "resume") return { kind: rest };
  return { kind: "set", objective: rest };
}

export interface GoalQueueSummary {
  queuedCount: number;
  replacementGoal: string | null;
  hasQueuedClear: boolean;
  hasQueuedControl: boolean;
}

/** Summarizes queued `/goal` effects in execution order so `Clear` never hits a later goal silently. */
export function inspectGoalQueue(queue: readonly QueuedMessage[]): GoalQueueSummary {
  let replacementGoal: string | null = null;
  let hasQueuedClear = false;
  let hasQueuedControl = false;
  for (const item of queue) {
    const action = parseQueuedGoalCommand(item.prompt);
    if (!action) continue;
    if (action.kind === "set") {
      replacementGoal = action.objective;
      hasQueuedClear = false;
    } else if (action.kind === "clear") {
      hasQueuedClear = true;
    } else {
      hasQueuedControl = true;
    }
  }
  return { queuedCount: queue.length, replacementGoal, hasQueuedClear, hasQueuedControl };
}

type ClearPromptState =
  | { kind: "confirm"; threadId: string; objective: string; queuedCount: number; hasQueuedControl: boolean }
  | { kind: "blocked"; threadId: string; objective: string; reason: "replacement" | "already_cleared"; replacementGoal: string | null };

/** The goal at the end of the thread, and the words that change it. */
export function GoalLine({ thread, canPause }: { thread: Thread; canPause: boolean }) {
  const goal = thread.goal;
  const refreshThread = useWorkspace((store) => store.refreshThread);
  const pushToast = useUi((store) => store.pushToast);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<{ objective: string; message: string } | null>(null);
  const [clearPrompt, setClearPrompt] = useState<ClearPromptState | null>(null);
  const busyRef = useRef(false);
  const mounted = useRef(true);
  const requestIdRef = useRef(0);
  const queueAbortRef = useRef<AbortController | null>(null);
  const confirmInFlightRef = useRef<Promise<void> | null>(null);
  const clearBtnRef = useRef<HTMLButtonElement>(null);
  const latestRef = useRef({ threadId: thread.id, activeRunId: thread.active_run?.id ?? null, objective: goal?.objective ?? null });
  useLayoutEffect(() => {
    latestRef.current = { threadId: thread.id, activeRunId: thread.active_run?.id ?? null, objective: goal?.objective ?? null };
  });

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      requestIdRef.current += 1;
      queueAbortRef.current?.abort();
      confirmInFlightRef.current = null;
    };
  }, []);

  const currentObjective = goal?.objective ?? null;
  const resetClearState = () => {
    requestIdRef.current += 1;
    queueAbortRef.current?.abort();
    queueAbortRef.current = null;
    confirmInFlightRef.current = null;
    busyRef.current = false;
    setBusy(false);
    setClearPrompt(null);
    setError(null);
  };
  useEffect(resetClearState, [thread.id]);
  useEffect(() => { if (currentObjective === null) resetClearState(); }, [currentObjective]);

  if (!goal) return null;

  const send = async (prompt: string) => {
    if (busyRef.current) return;
    busyRef.current = true;
    setBusy(true);
    setError(null);
    const reqId = ++requestIdRef.current;
    const expectedThreadId = thread.id;
    const expectedObjective = goal.objective;
    try {
      await (thread.active_run ? api.enqueue(expectedThreadId, prompt, []) : api.startRun(expectedThreadId, prompt));
      if (!mounted.current || requestIdRef.current !== reqId) return;
      void refreshThread(expectedThreadId);
    } catch (failure: unknown) {
      if (!mounted.current || requestIdRef.current !== reqId) return;
      const message = `Couldn't change the goal. ${toFailure(failure).message}`;
      setError({ objective: expectedObjective, message });
      pushToast(message);
    } finally {
      if (mounted.current && requestIdRef.current === reqId) {
        busyRef.current = false;
        setBusy(false);
      }
    }
  };

  const requestClear = async () => {
    if (busyRef.current) return;
    if (!thread.active_run) { await send("/goal clear"); return; }
    busyRef.current = true;
    setBusy(true);
    setError(null);
    const reqId = ++requestIdRef.current;
    const expectedThreadId = thread.id;
    const expectedObjective = goal.objective;
    queueAbortRef.current?.abort();
    const controller = new AbortController();
    queueAbortRef.current = controller;
    try {
      const queue = await api.queue(expectedThreadId, controller.signal);
      if (!mounted.current || requestIdRef.current !== reqId || controller.signal.aborted) return;
      const current = latestRef.current;
      if (current.threadId !== expectedThreadId || current.objective === null) return;
      if (current.objective !== expectedObjective) {
        setError({
          objective: current.objective,
          message: `The goal changed to “${current.objective}” while checking queued messages. Review it before clearing.`,
        });
        return;
      }
      const summary = inspectGoalQueue(Array.isArray(queue) ? queue : []);
      if (summary.hasQueuedClear || summary.replacementGoal !== null) {
        setClearPrompt({
          kind: "blocked",
          threadId: expectedThreadId,
          objective: expectedObjective,
          reason: summary.hasQueuedClear ? "already_cleared" : "replacement",
          replacementGoal: summary.replacementGoal,
        });
        return;
      }
      setClearPrompt({
        kind: "confirm",
        threadId: expectedThreadId,
        objective: expectedObjective,
        queuedCount: summary.queuedCount,
        hasQueuedControl: summary.hasQueuedControl,
      });
    } catch (failure: unknown) {
      if (!mounted.current || requestIdRef.current !== reqId || controller.signal.aborted) return;
      const message = `Couldn't check queued messages before clearing the goal. ${toFailure(failure).message}`;
      setError({ objective: expectedObjective, message });
      pushToast(message);
    } finally {
      if (queueAbortRef.current === controller) queueAbortRef.current = null;
      if (mounted.current && requestIdRef.current === reqId) {
        busyRef.current = false;
        setBusy(false);
      }
    }
  };

  const staleGoal = clearPrompt !== null && (clearPrompt.threadId !== thread.id || clearPrompt.objective !== goal.objective);
  const staleNotice = staleGoal ? (
    <p className="field-error" role="alert">
      The active goal changed to “{goal.objective}” while this dialog was open.{" "}
      {clearPrompt?.kind === "blocked" ? "Close and review the current goal." : "Cancel and review the current goal before clearing."}
    </p>
  ) : null;

  const confirmQueuedClear = (): Promise<void> => {
    if (confirmInFlightRef.current) return confirmInFlightRef.current;
    if (!clearPrompt || clearPrompt.kind !== "confirm") return Promise.resolve();
    const pending = clearPrompt;
    const reqId = ++requestIdRef.current;
    const run = (async () => {
      let controller: AbortController | null = null;
      try {
        const assertCurrentGoal = () => {
          const cur = latestRef.current;
          if (cur.threadId !== pending.threadId || cur.objective !== pending.objective) {
            throw new ApiFailure("stale", "The active goal changed before clearing. Cancel and review the current goal.", 409);
          }
          return cur;
        };
        const current = assertCurrentGoal();
        let activeRunId = current.activeRunId;
        if (activeRunId) {
          queueAbortRef.current?.abort();
          controller = new AbortController();
          queueAbortRef.current = controller;
          const queue = await api.queue(pending.threadId, controller.signal);
          if (!mounted.current || requestIdRef.current !== reqId || controller.signal.aborted) return;
          activeRunId = assertCurrentGoal().activeRunId;
          const summary = inspectGoalQueue(Array.isArray(queue) ? queue : []);
          if (summary.hasQueuedClear || summary.replacementGoal !== null) {
            setClearPrompt({
              kind: "blocked",
              threadId: pending.threadId,
              objective: pending.objective,
              reason: summary.hasQueuedClear ? "already_cleared" : "replacement",
              replacementGoal: summary.replacementGoal,
            });
            throw new ApiFailure(
              "conflict",
              summary.replacementGoal ? `Replacement goal “${summary.replacementGoal}” is queued.` : "A /goal clear command is already queued.",
              409,
            );
          }
        }
        await (activeRunId ? api.enqueue(pending.threadId, "/goal clear", []) : api.startRun(pending.threadId, "/goal clear"));
        if (!mounted.current || requestIdRef.current !== reqId) return;
        void refreshThread(pending.threadId);
      } finally {
        if (controller && queueAbortRef.current === controller) queueAbortRef.current = null;
      }
    })();
    confirmInFlightRef.current = run;
    return run.finally(() => {
      if (confirmInFlightRef.current === run) confirmInFlightRef.current = null;
    });
  };

  const visibleError = error && error.objective === goal.objective ? error.message : null;
  const paused = goal.status === "paused";
  return (
    <>
      <p className="end-line">
        <Target size={14} aria-hidden />
        <span className="end-line-text">
          Goal: {goal.objective}
          {goal.status === "active" ? "" : ` (${goal.status.replace(/_/g, " ")})`}
        </span>
        {canPause ? (
          <button type="button" className="text-action" disabled={busy} aria-busy={busy || undefined} onClick={() => void send(paused ? "/goal resume" : "/goal pause")}>
            {paused ? "Resume" : "Pause"}
          </button>
        ) : null}
        <button ref={clearBtnRef} type="button" className="text-action" disabled={busy} aria-busy={busy || undefined} onClick={() => void requestClear()}>
          Clear
        </button>
      </p>
      {visibleError ? <p className="field-error" role="alert">{visibleError}</p> : null}
      {clearPrompt?.kind === "blocked" ? (
        <Dialog
          title={clearPrompt.reason === "replacement" ? `Can’t clear only “${clearPrompt.objective}”` : "Goal clear already queued"}
          onClose={() => setClearPrompt(null)}
          fallbackFocus={() => clearBtnRef.current}
          footer={<Button tone="primary" data-dialog-focus onClick={() => setClearPrompt(null)}>Close</Button>}
        >
          <p>Current goal: <strong>{clearPrompt.objective}</strong>.</p>
          {clearPrompt.reason === "replacement" ? (
            <p>
              A replacement goal (<strong>{clearPrompt.replacementGoal}</strong>) is already queued to run after the current turn.
              Because <code>/goal clear</code> runs at the end of the queue, queuing it now would remove{" "}
              <strong>{clearPrompt.replacementGoal}</strong> instead of just <strong>{clearPrompt.objective}</strong>. Remove the
              queued <code>/goal</code> message or wait for it to run first.
            </p>
          ) : (
            <p>
              A <code>/goal clear</code> command is already queued to run after the current turn
              {clearPrompt.replacementGoal ? <> (after queued goal <strong>{clearPrompt.replacementGoal}</strong>)</> : null}.
            </p>
          )}
          {staleNotice}
        </Dialog>
      ) : null}
      {clearPrompt?.kind === "confirm" ? (
        <ConfirmDialog
          title="Queue clearing this goal?"
          confirmLabel="Queue clear"
          tone="danger"
          cancelFocus
          confirmDisabled={staleGoal}
          fallbackFocus={() => clearBtnRef.current}
          onConfirm={confirmQueuedClear}
          onClose={() => setClearPrompt(null)}
        >
          <p>Current goal: <strong>{clearPrompt.objective}</strong>.</p>
          {clearPrompt.queuedCount > 0 ? (
            <p>
              A run is active and {clearPrompt.queuedCount} {clearPrompt.queuedCount === 1 ? "message is" : "messages are"} queued ahead of it.
              Queuing <code>/goal clear</code> runs after those queued messages and will clear whatever goal is active then,
              including any replacement goal added before it runs.
            </p>
          ) : (
            <p>
              A run is active, so <code>/goal clear</code> will be queued to run after the current turn finishes. If another
              goal is queued or set before it runs, this will clear that later goal.
            </p>
          )}
          {clearPrompt.hasQueuedControl ? <p>A queued goal pause or resume command is also ahead of it in the queue.</p> : null}
          {staleNotice}
        </ConfirmDialog>
      ) : null}
    </>
  );
}

/** A solo run uses the same quiet activity cue as a delegated run. */
export function RunStatusLine({ thread }: { thread: Thread }) {
  const state = threadRunState(thread);
  const active = thread.active_run;
  const log = useThreadLogs((store) => store.logs[thread.id]);
  const tools = useMemo(() => liveRunTools(log, active, thread.id), [log, active, thread.id]);
  const putThread = useWorkspace((store) => store.putThread);
  const pushToast = useUi((store) => store.pushToast);

  if (!state) return <div className="thread-state" role="status" />;
  if (!active) {
    // Failed and cancelled runs already have a notice in the log.
    const settledAt = thread.lifecycle?.settled_at;
    return (
      <div className="thread-state" role="status">
        <span className={state === "interrupted" ? "run-status" : "sr-only"}>{runStateLabels[state]}</span>
        {settledAt ? (
          <p className="end-line">
            <CircleCheck size={14} aria-hidden />
            Settled {relativeTime(settledAt).toLowerCase()}
            <button
              type="button"
              className="text-action"
              onClick={() => {
                void api.patchThread(thread.id, { settled: false }).then(
                  putThread,
                  (failure: unknown) => pushToast(`Couldn't unsettle the thread. ${toFailure(failure).message}`),
                );
              }}
            >
              Unsettle
            </button>
          </p>
        ) : null}
      </div>
    );
  }

  if (state === "awaiting_approval") return null;
  if (state === "running") {
    const toolOnly = log?.runs[active.id]?.chiefCommsMode === "tool_only" || active.chief_comms_mode === "tool_only";
    if (toolOnly) {
      return <ChiefLiveStatus key={active.id} threadId={thread.id} runId={active.id} since={active.started_at} tools={tools} />;
    }
    return <Working key={active.id} row={{ kind: "working", key: active.id, since: active.started_at }} tools={tools} />;
  }
  return <div className="thread-state run-status-row" role="status">{runStateLabels[state]}</div>;
}

/** Inline expandable background work strip directly under the thread status line. */
export function BackgroundWorkLine({
  thread,
  bots,
  onSelectBot,
}: {
  thread: Thread;
  bots?: readonly DelegatedBotSummary[];
  onSelectBot?: (botId: string) => void;
}) {
  const log = useThreadLogs((store) => store.logs[thread.id]);
  const pullEntry = useThreadPullEntry(thread.id);
  const [servers, setServers] = useState<LocalServer[]>([]);
  const activeRunId = thread.active_run?.id ?? null;

  useEffect(() => {
    const controller = new AbortController();
    let active = true;
    listThreadServers(thread.id, controller.signal)
      .then((list) => {
        if (!active) return;
        const next = Array.isArray(list) ? list : [];
        setServers((prev) => (prev.length === 0 && next.length === 0 ? prev : next));
      })
      .catch(() => {
        if (!active) return;
        setServers((prev) => (prev.length === 0 ? prev : []));
      });
    return () => {
      active = false;
      controller.abort();
    };
  }, [thread.id, activeRunId]);

  const summary = useMemo(
    () =>
      buildBackgroundWorkSummary({
        bots,
        subagents: log?.subagents,
        hasActiveRun: activeRunId !== null,
        backgroundTasks: log?.backgroundTasks,
        servers,
        pullRows: pullEntry.rows,
        watchedByRepo: pullEntry.watchedByRepo,
      }),
    [bots, log?.subagents, activeRunId, log?.backgroundTasks, servers, pullEntry.rows, pullEntry.watchedByRepo],
  );

  const lookup = useRef<AbortController | null>(null);
  useLayoutEffect(() => () => lookup.current?.abort(), [thread.id, thread.project_id, activeRunId]);

  const handleSelectItem = useCallback(
    (item: BackgroundWorkItem) => {
      lookup.current?.abort();
      const leaveFocusIfNeeded = () => {
        if (useFocusView.getState().threadId === thread.id) useFocusView.getState().leave();
      };
      switch (item.target.kind) {
        case "bot":
          leaveFocusIfNeeded();
          if (onSelectBot) onSelectBot(item.target.botId);
          else useUi.getState().openPanelTab(SESSION_TAB);
          return;
        case "subagent": {
          const controller = new AbortController();
          lookup.current = controller;
          void resolveWorker(thread.id, thread.project_id, item.target, controller.signal).then((child) => {
            if (controller.signal.aborted) return;
            if (child) navigate({ name: "thread", id: child });
            else {
              leaveFocusIfNeeded();
              openActivityDetails(thread.id);
            }
          });
          return;
        }
        case "background_task":
          leaveFocusIfNeeded();
          if (item.target.taskKind === "shell") {
            useUi.getState().openPanelTab("terminal");
          } else {
            openActivityDetails(thread.id);
          }
          return;
        case "server":
          useUi.getState().showInBrowser(item.target.url);
          return;
        case "pull":
          navigate({
            name: "pulls",
            project: thread.project_id,
            number: item.target.number,
            ...(item.target.repoId ? { repo: item.target.repoId } : {}),
          });
          return;
      }
    },
    [onSelectBot, thread.id, thread.project_id],
  );

  return <BackgroundWorkStrip summary={summary} onSelectItem={handleSelectItem} />;
}
