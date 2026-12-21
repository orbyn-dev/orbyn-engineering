import { useEffect, useState } from "react";
import { ApiFailure } from "../../../api/client";
import type { CrewGoal } from "../../../generated/CrewGoal";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useConnection } from "../../../product/state/connection";
import { navigate, routeHref } from "../../../product/state/route";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useWorkspace } from "../../../product/state/workspace";
import { Button, LinkButton } from "../../../ui/controls";
import { ConfirmDialog } from "../../../ui/Dialog";
import { NativeSelect } from "../../../ui/native";
import { controlCrewGoal, getThreadBots, startCrewGoal, subscribeThreadChannel } from "./crewChannelApi";
import { goalStopKey, runPendingStop, usePendingStop } from "../writes/pendingStops";
import { CrewGoalRows } from "./CrewGoalRows";
import { CrewGoalSummary } from "./CrewGoalSummary";
import { goalActivitySummary, goalLabels } from "./goalRows";
import "./crewGoal.css";

export function CrewGoalActivity({
  projectId, requested, goals = {},
}: {
  projectId: string;
  requested?: string;
  goals?: Record<string, CrewGoal>;
}) {
  const threads = useWorkspace((state) => state.threads);
  const recent = Object.keys(goals).filter((id) => {
    const thread = threads[id];
    return thread?.project_id === projectId && !thread.scratch && !thread.project_removed &&
      !thread.lifecycle?.parent_thread_id && thread.lifecycle?.relation !== "subagent" && !thread.lifecycle?.archived_at;
  });
  const lead = requested ? threads[requested] : undefined;
  // A chat link may identify a thread outside the recent Activity sample.
  const threadId = requested ?? recent[0];
  if (!threadId) return null;
  if (requested && (!lead || lead.project_id !== projectId || lead.project_removed || lead.lifecycle?.parent_thread_id ||
      lead.lifecycle?.relation === "subagent" || lead.lifecycle?.archived_at || lead.scratch)) {
    return <p role="status">This goal’s thread is unavailable in this project.</p>;
  }
  const ids = requested && !recent.includes(requested) ? [requested, ...recent] : recent;
  return (
    <section className="cg" aria-label="Parallel runs">
      {ids.length > 1 && (
        <label className="cg-options">
          Recent goals
          <NativeSelect
            ariaLabel="Recent goals"
            options={ids.map((id) => ({
              value: id,
              label: goals[id]?.plan.objective ?? threads[id]?.title ?? id,
            }))}
            value={threadId}
            onChange={(value) => navigate({ name: "crew", tab: "activity", repo: projectId, goal: value })}
          />
        </label>
      )}
      <LiveGoal key={threadId} threadId={threadId} />
    </section>
  );
}

function LiveGoal({ threadId }: { threadId: string }) {
  const read = useAsync("crew-goal:" + threadId, async (signal, { force, background }) => {
    const channel = await getThreadBots(threadId, signal, force || background);
    if (channel.thread_id !== threadId) throw new ApiFailure("channel_mismatch", "Couldn’t verify this goal’s thread.", 0);
    return channel.goal ?? null;
  });
  const { reload } = read;
  const [disconnected, setDisconnected] = useState(false);
  useEffect(() => {
    // SSE carries the compact bot list. Coalesce updates and read the authoritative goal with its attempts.
    let refresh: number | undefined;
    const stop = subscribeThreadChannel(threadId, {
      onEvent: () => {
        setDisconnected(false);
        if (refresh !== undefined) return;
        refresh = window.setTimeout(() => {
          refresh = undefined;
          void reload();
        }, 250);
      },
      onError: () => setDisconnected(true),
    });
    return () => {
      window.clearTimeout(refresh);
      stop();
    };
  }, [threadId, reload]);
  const goal = read.data;
  const stale = read.status === "error" || disconnected;
  return (
    <>
      {stale && (
        <div className="ch-partial-error" role="status">
          <span>{read.error?.message ?? "Live updates disconnected. The last result may be outdated."}</span>
          <Button small onClick={() => void read.reloadNow()}>Refresh</Button>
        </div>
      )}
      {read.status === "loading" && <p role="status">Reading goal…</p>}
      {read.status === "ready" && !goal && <p role="status">There is no goal in this thread.</p>}
      {goal && <GoalPanel key={goal.id} goal={goal} threadId={threadId} update={read.setData} refresh={read.reloadNow} stale={stale} />}
    </>
  );
}

function formatAcceptance(acceptance: string | readonly string[]): string {
  const parts = typeof acceptance === "string" ? acceptance.split(/\r?\n/) : acceptance;
  return parts.map((part) => part.trim()).filter(Boolean).join(" · ");
}

function GoalPanel({ goal, threadId, update, refresh, stale }: {
  goal: CrewGoal;
  threadId: string;
  update: (next: CrewGoal) => void;
  refresh: () => Promise<unknown>;
  stale: boolean;
}) {
  const [confirming, setConfirming] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string>();
  const stopping = usePendingStop(goalStopKey(goal.id));
  const remote = useConnection((state) => state.remote);
  const thread = useWorkspace((state) => state.threads[threadId]);
  const activity = stale ? "" : goalActivitySummary(goal);
  const planning = goal.state === "planning";
  const retryable = goal.state === "plan_failed" || goal.state === "exhausted";
  const paused = goal.state === "paused";
  const open = paused || goal.state === "active";
  const canStop = (open || planning) && !remote;
  useEffect(() => {
    if (!canStop) setConfirming(false);
  }, [canStop]);
  const delivery = goal.plan.delivery === "merge" ? "Verified merge" : goal.plan.delivery === "pr" ? "Pull request" : "Patch";
  const restart = async () => {
    if (saving || remote || stale || !retryable || !thread || thread.active_run) return;
    const { objective, acceptance, delivery } = goal.plan;
    const prompt = [
      "Run as a Crew goal",
      "Objective: " + objective,
      "Acceptance: " + acceptance,
      "Delivery: " + delivery,
    ].join("\n");
    setSaving(true);
    setError(undefined);
    try {
      const run = await startCrewGoal(threadId, prompt, goal.id);
      useThreadLogs.getState().addPrompt(threadId, { runId: run.id, text: prompt });
    } catch (failure) {
      setError(toFailure(failure).message);
    } finally {
      void useWorkspace.getState().refreshThread(threadId);
      await refresh();
      setSaving(false);
    }
  };
  const toggle = async () => {
    setSaving(true);
    setError(undefined);
    try {
      update(await controlCrewGoal(threadId, goal.id, paused ? "resume" : "pause"));
    } catch (failure) {
      setError(toFailure(failure).message);
    } finally {
      setSaving(false);
    }
  };
  return (
    <>
      <div className="cg-head">
        <div>
          <small>Parallel runs · {goalLabels[goal.state] ?? goal.state} · {delivery}</small>
          <h2>{goal.plan.objective}</h2>
        </div>
        <div className="cg-actions">
          <LinkButton small href={routeHref({ name: "thread", id: threadId })}>{open ? "Steer in chat" : "Open thread"}</LinkButton>
          {open && !remote && (
            <Button small busy={saving} disabled={stale || stopping} onClick={() => void toggle()}>{paused ? "Resume" : "Pause"}</Button>
          )}
          {canStop && (
            <Button
              small
              busy={stopping}
              disabled={saving}
              title="Stop entire parallel run"
              aria-description="Stops all active workers and cancels queued tasks for this parallel run. Existing changes and receipts are kept."
              data-stop-scope="parallel-run"
              onClick={() => setConfirming(true)}
            >
              {stopping ? "Stopping…" : "Stop"}
            </Button>
          )}
          {retryable && !remote && (
            <Button small busy={saving} disabled={stale || !thread || Boolean(thread.active_run)} onClick={() => void restart()}>
              {goal.state === "exhausted" ? "Start a new goal" : "Try again"}
            </Button>
          )}
        </div>
      </div>
      <p><strong>Acceptance</strong> · {formatAcceptance(goal.plan.acceptance)}</p>
      {activity && <small>{activity}</small>}
      {goal.summary && goal.plan.steps.length === 0 && goal.attempts.length === 0 && <p>{goal.summary}</p>}
      {planning && <p role="status">The lead is preparing the plan.</p>}
      {goal.state === "plan_failed" && <p role="status">The lead finished without a valid plan. Try again with the same goal or edit it in chat.</p>}
      {goal.state === "exhausted" && <p role="status">A task used all three attempts. Start a new goal with the same requirements or revise them in chat.</p>}
      {retryable && thread?.active_run && <p role="status">Wait for the current turn to finish before trying again.</p>}
      {paused && <p role="status">New assignments are paused. Already assigned work can finish.</p>}
      {error && <p className="field-error" role="alert">{error}</p>}
      {(goal.plan.steps.length > 0 || goal.attempts.length > 0) && <CrewGoalSummary goal={goal} stale={stale} />}
      {goal.plan.steps.length > 0 && <CrewGoalRows goal={goal} stale={stale} />}
      {confirming && canStop && (
        <ConfirmDialog
          title="Stop this goal?"
          tone="danger"
          cancelFocus
          confirmLabel="Stop goal"
          confirmDisabled={stopping}
          onClose={() => setConfirming(false)}
          onConfirm={async () => {
            const pending = runPendingStop(goalStopKey(goal.id), async () => {
              update(await controlCrewGoal(threadId, goal.id, "stop"));
            });
            if (pending !== false) await pending;
          }}
        >
          <p data-stop-scope="parallel-run">
            <strong>Stop scope: entire parallel run.</strong> Stop work on “{goal.plan.objective}” and cancel its queued assignments. To stop one worker only, open that worker’s conversation in the thread. Existing changes, checks and receipts are kept.
          </p>
        </ConfirmDialog>
      )}
    </>
  );
}
