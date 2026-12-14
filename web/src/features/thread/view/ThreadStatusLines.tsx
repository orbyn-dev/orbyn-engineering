import { Brain, CircleCheck, Loader2, Target } from "lucide-react";
import { useMemo } from "react";
import type { RunState, Thread } from "../../../api/types";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import { relativeTime } from "../../../lib/format";
import { toFailure } from "../../../lib/useAsync";
import { runStateLabels } from "../../../product/runs/stateLabels";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { liveRunTools } from "../../../product/timeline/liveRunTools";
import { isBotWaitingApproval } from "../../crew";
import { threadRunState } from "../../workspace";
import { api } from "../api";
import { botStatusLabelOf } from "../crew/botMapping";

const statusSentence = (state: RunState, tools: number): string => {
  if (state === "running") {
    if (tools === 0) return "Thinking";
    return tools === 1 ? "Waiting on 1 tool" : `Waiting on ${tools} tools`;
  }
  return runStateLabels[state];
};

/** The goal at the end of the thread, and the words that change it. */
export function GoalLine({ thread, canPause }: { thread: Thread; canPause: boolean }) {
  const goal = thread.goal;
  const refreshThread = useWorkspace((store) => store.refreshThread);
  const pushToast = useUi((store) => store.pushToast);
  if (!goal) return null;
  const send = (prompt: string) => {
    (thread.active_run ? api.enqueue(thread.id, prompt, []) : api.startRun(thread.id, prompt)).then(
      () => void refreshThread(thread.id),
      (failure: unknown) => pushToast(`Couldn't change the goal. ${toFailure(failure).message}`),
    );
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
        <button type="button" className="text-action" onClick={() => send(paused ? "/goal resume" : "/goal pause")}>
          {paused ? "Resume" : "Pause"}
        </button>
      ) : null}
      <button type="button" className="text-action" onClick={() => send("/goal clear")}>
        Clear
      </button>
    </p>
  );
}

/** The server's run state, with the Stop action, at the end of the conversation. */
export function RunStatusLine({
  thread,
  activeBots = [],
}: {
  thread: Thread;
  activeBots?: readonly DelegatedBotSummary[];
}) {
  const state = threadRunState(thread);
  const active = thread.active_run;
  const log = useThreadLogs((store) => store.logs[thread.id]);
  const tools = useMemo(() => liveRunTools(log, active, thread.id), [log, active, thread.id]);
  const putThread = useWorkspace((store) => store.putThread);

  if (!active && activeBots.length > 0) {
    const allWaiting = activeBots.every((bot) => isBotWaitingApproval(bot));
    const verb = allWaiting ? "waiting" : "working";
    const label = activeBots.length === 1 ? `1 bot ${verb}` : `${activeBots.length} bots ${verb}`;
    const detail = activeBots.map((bot) => `${bot.bot_name} (${botStatusLabelOf(bot)})`).join(", ");
    return (
      <div className="thread-state run-status-row" role="status">
        <Loader2 size={14} className="spin" aria-hidden />
        <span className="run-status">{label}</span>
        <span className="run-status-detail">{detail}</span>
      </div>
    );
  }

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
                void api.patchThread(thread.id, { settled: false }).then(putThread);
              }}
            >
              Unsettle
            </button>
          </p>
        ) : null}
      </div>
    );
  }

  // The approval row itself says what the run is waiting for.
  if (state === "awaiting_approval") {
    return (
      <div className="thread-state" role="status">
        <span className="sr-only">Approval</span>
      </div>
    );
  }

  return (
    <div className="thread-state run-status-row" role="status">
      {tools.length === 0 ? <Brain size={14} aria-hidden /> : <Loader2 size={14} className="spin" aria-hidden />}
      <span className="run-status">{statusSentence(state, tools.length)}</span>
      {tools.length > 0 ? (
        <span className="run-status-detail">{tools.map((tool) => tool.name).join(", ")}</span>
      ) : null}
    </div>
  );
}
