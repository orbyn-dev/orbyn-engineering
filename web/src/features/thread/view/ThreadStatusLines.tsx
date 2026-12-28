import { CircleCheck, Target } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { LocalServer, Thread } from "../../../api/types";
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
import { openActivityDetails } from "../../panels";
import { useThreadPullEntry } from "../../pulls";
import { resolveWorker } from "../background/workerNavigation";
import { BackgroundWorkStrip } from "../background/BackgroundWorkStrip";
import { buildBackgroundWorkSummary, type BackgroundWorkItem } from "../background/backgroundWorkModel";
import { ChiefLiveStatus } from "../crew/chiefComms/ChiefLiveStatus";
import { Working } from "../timeline/items";
import { threadRunState } from "../../workspace";
import { api, listThreadServers } from "../api";

/** The goal at the end of the thread, and the words that change it. */
export function GoalLine({ thread, canPause }: { thread: Thread; canPause: boolean }) {
  const goal = thread.goal;
  const refreshThread = useWorkspace((store) => store.refreshThread);
  const pushToast = useUi((store) => store.pushToast);
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);
  const mounted = useRef(true);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  if (!goal) return null;
  const send = async (prompt: string) => {
    if (busyRef.current) return;
    busyRef.current = true;
    setBusy(true);
    try {
      await (thread.active_run ? api.enqueue(thread.id, prompt, []) : api.startRun(thread.id, prompt));
      void refreshThread(thread.id);
    } catch (failure: unknown) {
      pushToast(`Couldn't change the goal. ${toFailure(failure).message}`);
    } finally {
      busyRef.current = false;
      if (mounted.current) setBusy(false);
    }
  };
  const paused = goal.status === "paused";
  return (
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
      <button type="button" className="text-action" disabled={busy} aria-busy={busy || undefined} onClick={() => void send("/goal clear")}>
        Clear
      </button>
    </p>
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
