import { CircleCheck, Target } from "lucide-react";
import { useMemo } from "react";
import type { Thread } from "../../../api/types";
import { relativeTime } from "../../../lib/format";
import { toFailure } from "../../../lib/useAsync";
import { runStateLabels } from "../../../product/runs/stateLabels";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { liveRunTools } from "../../../product/timeline/liveRunTools";
import { Working } from "../timeline/items";
import { threadRunState } from "../../workspace";
import { api } from "../api";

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

/** A solo run uses the same quiet activity cue as a delegated run. */
export function RunStatusLine({ thread }: { thread: Thread }) {
  const state = threadRunState(thread);
  const active = thread.active_run;
  const log = useThreadLogs((store) => store.logs[thread.id]);
  const tools = useMemo(() => liveRunTools(log, active, thread.id), [log, active, thread.id]);
  const putThread = useWorkspace((store) => store.putThread);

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

  if (state === "awaiting_approval") return null;
  if (state === "running") {
    return <Working key={active.id} row={{ kind: "working", key: active.id, since: active.started_at }} tools={tools} />;
  }
  return <div className="thread-state run-status-row" role="status">{runStateLabels[state]}</div>;
}
