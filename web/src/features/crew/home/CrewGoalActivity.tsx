import { useEffect, useMemo, useRef, useState } from "react";
import { ApiFailure } from "../../../api/client";
import type { CrewGoal } from "../../../generated/CrewGoal";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useConnection } from "../../../product/state/connection";
import { navigate, routeHref } from "../../../product/state/route";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useWorkspace } from "../../../product/state/workspace";
import { Button, LinkButton } from "../../../ui/controls";
import { ConfirmDialog } from "../../../ui/Dialog";
import { NativeSelect } from "../../../ui/native";
import { Segmented } from "../../../ui/Segmented";
import { controlCrewGoal, getThreadBots, startCrewGoal, stopThreadBot, subscribeThreadChannel } from "./crewChannelApi";
import { goalStopKey, runPendingStop, usePendingStop } from "../writes/pendingStops";
import { CrewGoalRows, GoalDetails } from "./CrewGoalRows";
import { CrewGoalSummary } from "./CrewGoalSummary";
import { goalActivitySummary, goalLabels, goalRows } from "./goalRows";
import { LiveCrewBoard } from "./board/LiveCrewBoard";
import { applyLiveChannelEvent } from "./board/liveBoardModel";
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
    return { goal: channel.goal ?? null, bots: channel.bots };
  });
  const { reload, reloadNow } = read;
  const [disconnected, setDisconnected] = useState(false);
  const [liveBots, setLiveBots] = useState<readonly DelegatedBotSummary[] | null>(null);
  const [lastUpdatedAt, setLastUpdatedAt] = useState<string | null>(null);
  const lastSeqRef = useRef<number | null>(null);
  const sseEpochRef = useRef(0);
  useEffect(() => {
    setLiveBots(null);
    setLastUpdatedAt(null);
    lastSeqRef.current = null;
    sseEpochRef.current += 1;
  }, [threadId]);
  useEffect(() => {
    // Authoritative snapshot refresh supersedes transient SSE bot list.
    if (read.data) setLiveBots(null);
  }, [read.data]);
  useEffect(() => {
    // SSE carries the compact bot list. Coalesce updates and read the authoritative goal with its attempts.
    let refresh: number | undefined;
    const stop = subscribeThreadChannel(threadId, {
      onEvent: (event, _kind, seq) => {
        if (event.thread_id !== threadId) return;
        const guarded = applyLiveChannelEvent(lastSeqRef.current, {
          ...event,
          seq: event.seq ?? seq,
        });
        if (!guarded.accepted || !guarded.event) return;
        lastSeqRef.current = guarded.nextSeq;
        sseEpochRef.current += 1;
        setLiveBots(guarded.event.bots);
        setLastUpdatedAt(guarded.event.timestamp);
        setDisconnected(false);
        if (refresh !== undefined) return;
        refresh = window.setTimeout(() => {
          refresh = undefined;
          void reload();
        }, 250);
      },
      onReset: () => {
        setDisconnected(true);
        lastSeqRef.current = null;
        sseEpochRef.current += 1;
        void reloadNow();
      },
      onError: () => setDisconnected(true),
    });
    return () => {
      window.clearTimeout(refresh);
      stop();
    };
  }, [threadId, reload, reloadNow]);
  const goal = read.data?.goal ?? null;
  const bots = liveBots ?? read.data?.bots ?? [];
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
      {goal && (
        <GoalPanel
          key={goal.id}
          goal={goal}
          bots={bots}
          lastUpdatedAt={lastUpdatedAt}
          threadId={threadId}
          getSseEpoch={() => sseEpochRef.current}
          update={(next, nextBots, expectedEpoch) => {
            if (expectedEpoch !== undefined && sseEpochRef.current !== expectedEpoch) {
              void read.reloadNow();
              return;
            }
            read.setData({ goal: next, bots: [...(nextBots ?? bots)] });
          }}
          updateBots={(nextBots, expectedEpoch) => {
            if (sseEpochRef.current === expectedEpoch) setLiveBots(nextBots);
          }}
          refresh={read.reloadNow}
          stale={stale}
        />
      )}
    </>
  );
}

function formatAcceptance(acceptance: string | readonly string[]): string {
  const parts = typeof acceptance === "string" ? acceptance.split(/\r?\n/) : acceptance;
  return parts.map((part) => part.trim()).filter(Boolean).join(" · ");
}

type GoalViewMode = "board" | "stages" | "timeline";

function GoalPanel({ goal, bots, lastUpdatedAt, threadId, getSseEpoch, update, updateBots, refresh, stale }: {
  goal: CrewGoal;
  bots: readonly DelegatedBotSummary[];
  lastUpdatedAt: string | null;
  threadId: string;
  getSseEpoch: () => number;
  update: (next: CrewGoal, nextBots?: readonly DelegatedBotSummary[], expectedEpoch?: number) => void;
  updateBots: (next: readonly DelegatedBotSummary[], expectedEpoch: number) => void;
  refresh: () => Promise<unknown>;
  stale: boolean;
}) {
  const [view, setView] = useState<GoalViewMode>("stages");
  const [selectedStepId, setSelectedStepId] = useState<string | null>(null);
  const [confirming, setConfirming] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string>();
  const stopping = usePendingStop(goalStopKey(goal.id));
  const remote = useConnection((state) => state.remote);
  const thread = useWorkspace((state) => state.threads[threadId]);
  const rows = useMemo(() => goalRows(goal, stale), [goal, stale]);
  const stepTitles = useMemo(() => new Map(goal.plan.steps.map((step) => [step.id, step.title])), [goal.plan.steps]);
  const activeRow = rows.find((row) => row.step.id === selectedStepId) ?? rows[0];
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
  const pauseWorker = async (botId: string) => {
    if (saving || remote || stale) return;
    const epoch = getSseEpoch();
    setSaving(true);
    setError(undefined);
    try {
      const next = await stopThreadBot(threadId, botId);
      if (next.goal) {
        update(next.goal, next.bots, epoch);
      } else {
        updateBots(next.bots, epoch);
      }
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
          {view !== "board" && open && !remote && (
            <Button small busy={saving} disabled={stale || stopping} onClick={() => void toggle()}>{paused ? "Resume" : "Pause"}</Button>
          )}
          {view !== "board" && canStop && (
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
      {goal.plan.steps.length > 0 && (
        <>
          <div className="cg-options">
            <Segmented<GoalViewMode>
              label="Parallel runs view"
              options={[
                { value: "board", label: "Board" },
                { value: "stages", label: "Stages" },
                { value: "timeline", label: "Timeline" },
              ]}
              value={view}
              onChange={setView}
            />
            <small>
              {view === "timeline"
                ? "Local time · Dashed bars show time in queue."
                : view === "board"
                  ? "Live Crew Board · Use arrow keys to move between cards."
                  : "Select a task for decisions and evidence."}
            </small>
          </div>
          {view === "board" ? (
            <LiveCrewBoard
              goal={goal}
              threadId={threadId}
              bots={bots}
              stale={stale}
              lastUpdatedAt={lastUpdatedAt}
              remote={remote}
              saving={saving}
              selectedStepId={selectedStepId}
              onSelectStep={setSelectedStepId}
              onStopNewWork={toggle}
              onPauseWorkerInput={pauseWorker}
              onCancelRun={() => setConfirming(true)}
              inspectorContent={activeRow ? <GoalDetails row={activeRow} stepTitles={stepTitles} /> : undefined}
            />
          ) : (
            <CrewGoalRows
              goal={goal}
              stale={stale}
              view={view}
              onViewChange={setView}
              hideViewSwitch
              selectedStepId={selectedStepId}
              onSelectStep={setSelectedStepId}
            />
          )}
        </>
      )}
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
