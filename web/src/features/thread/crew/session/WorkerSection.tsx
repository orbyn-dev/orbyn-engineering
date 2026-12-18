import { useState } from "react";
import type { CrewPolicyRead } from "../../../../generated/CrewPolicyRead";
import { useUi } from "../../../../product/state/ui";
import { newClientMessageId } from "../direct/directModel";
import { postDirectBotMessage } from "./sessionViewApi";
import { clearLiveHumanStop } from "../continuity/liveStop";
import { todoSummary } from "../todos/ToDoDock";
import {
  checkpointDetailLines,
  checkpointWorkerLine,
  formatCount,
  shortClock,
  workerGroupLabel,
} from "./sessionFormat";
import { planRecoveryDetailLines, planRecoveryRowLine } from "./sessionNotices";
import { durableProgressCopy } from "./progress/sessionProgress";
import { SessionStatsGrid } from "./progress/SessionStatsGrid";
import { WorkerRunDetail } from "./progress/WorkerRunDetail";
import { RestoreContextAction } from "../restoreContext/RestoreContextAction";
import { digestPrefix, restoreBytesText, restoreStateLine, restoreSummaryOf } from "../restoreContext/restoreContext";
import type { WorkerRow } from "./sessionRows";

const GROUP_TONE: Record<string, string> = {
  attention: "wait",
  running: "info",
  waiting: "muted",
  settled: "good",
};

function rowDetail(row: WorkerRow): string {
  const parts = [row.activity];
  if (row.taskTitle) parts.push(row.taskTitle);
  if (row.elapsed) parts.push(row.elapsed);
  if (row.modeLabel) parts.push(row.modeLabel);
  return parts.join(" · ");
}

/** S10 durable progress + S4 stats in the expanded worker detail; every missing value reads Unknown. */
function WorkerProgressStats({ row }: { row: WorkerRow }) {
  const progress = durableProgressCopy(row.progress);
  return (
    <>
      <small
        className="crew-sp-durable-progress"
        data-durable-progress={progress.state}
        data-durable-progress-at={row.progress?.at ?? undefined}
        data-durable-progress-source={row.progress?.source ?? undefined}
      >
        {progress.line}
      </small>
      {progress.detail ? <small className="crew-sp-durable-detail">{progress.detail}</small> : null}
      <SessionStatsGrid stats={row.stats} ariaLabel="Worker statistics" progressState={row.progress ? "present" : "absent"} />
    </>
  );
}
/** Worker rows: attention, then running, waiting and settled; hover or focus shows mode, elapsed, usage, durable progress and stats. */
export function WorkerSection({
  rows,
  onOpenBot,
  threadId = null,
  trusted = false,
  onRefresh,
  policy = null,
  projectId = null,
  goalActive = false,
}: {
  rows: readonly WorkerRow[];
  onOpenBot: (botId: string) => void;
  /** K9-a: the parent conversation id; restored-context action is only shown for trusted threads. */
  threadId?: string | null;
  trusted?: boolean;
  onRefresh?: () => void;
  /** P0 A thread policy; a worker's launch policy wins when it is present. */
  policy?: CrewPolicyRead | null;
  projectId?: string | null;
  /** True only when the goal is explicitly active; otherwise no goal-Active copy. */
  goalActive?: boolean;
}) {
  const [focusedId, setFocusedId] = useState<string | null>(null);
  const [continuingId, setContinuingId] = useState<string | null>(null);
  const focused = rows.find((row) => row.worker.bot_id === focusedId) ?? null;
  const restoreDetail = focused ? restoreSummaryOf(focused.worker) : null;
  const continueWorker = (row: WorkerRow) => {
    const botId = row.worker.bot_id;
    if (!threadId || !projectId || !row.worker.worker_thread_id || continuingId !== null) return;
    clearLiveHumanStop(threadId, botId);
    setContinuingId(botId);
    void postDirectBotMessage(threadId, botId, {
      project_id: projectId,
      client_message_id: newClientMessageId(),
      text: "",
      action: "continue",
    })
      .then((res) => {
        if (res.message.status === "declined") useUi.getState().pushToast(res.message.reason ?? "Continue was declined.");
        onRefresh?.();
      })
      .catch(() => useUi.getState().pushToast("Couldn’t continue " + row.name + ". Try again."))
      .finally(() => setContinuingId(null));
  };
  return (
    <>
      <div className="crew-sp-rows" role="list" aria-label="Workers">
        {rows.map((row) => {
          const id = row.worker.bot_id;
          const restore = restoreSummaryOf(row.worker);
          return (
            <div key={id} role="listitem">
              <button
                type="button"
                className={"crew-sp-row" + (focusedId === id ? " focus" : "")}
                aria-label={row.name + " · " + rowDetail(row) + (row.checkpoint ? " · " + checkpointWorkerLine(row.checkpoint) : "") + (row.planRecovery ? " · " + planRecoveryRowLine(row.planRecovery) : "") + (restore ? " · " + restoreStateLine(restore) : "")}
                onClick={() => onOpenBot(id)}
                onMouseEnter={() => setFocusedId(id)}
                onMouseLeave={() => setFocusedId((current) => (current === id ? null : current))}
                onFocus={() => setFocusedId(id)}
                onBlur={() => setFocusedId((current) => (current === id ? null : current))}
              >
                <span className={"crew-sp-dot " + (GROUP_TONE[row.group] ?? "muted")} aria-hidden="true" />
                <span className="crew-sp-main">
                  <b>{row.name}</b>
                  <small>{rowDetail(row)}</small>
                  {row.checkpoint ? (
                    <small className="crew-sp-checkpoint-line" data-checkpoint-state={row.checkpoint.state}>
                      {checkpointWorkerLine(row.checkpoint)}
                    </small>
                  ) : null}
                  {row.planRecovery ? (
                    <small className="crew-sp-checkpoint-line crew-sp-plan-recovery-line" data-plan-recovery={row.planRecovery.state}>
                      {planRecoveryRowLine(row.planRecovery)}
                    </small>
                  ) : null}
                </span>
                <span className="crew-sp-meta">
                  <span className={"crew-sp-pill " + (GROUP_TONE[row.group] ?? "muted")}>{workerGroupLabel(row.group)}</span>
                </span>
              </button>
              {threadId ? (
                <div className="crew-sp-restore">
                  <RestoreContextAction threadId={threadId} worker={row.worker} trusted={trusted} onChanged={onRefresh} />
                </div>
              ) : null}
            </div>
          );
        })}
      </div>
      {focused ? (
        <div className="crew-sp-detail-card" role="note" aria-label={"Details for " + focused.name} data-session-progress={focused.progress ? "present" : "absent"}>
          <b>{focused.name}</b>
          <small>
            {focused.attemptNumber !== null ? "Attempt " + focused.attemptNumber : "Attempt Unknown"}
            {focused.attemptId ? " · " + focused.attemptId : ""}
            {" · "}Permission mode: {focused.modeLabel ?? "Unknown"} · Elapsed: {focused.elapsed ?? "Unknown"}
          </small>
          <small>
            Activity: {focused.activity}
            {focused.taskTitle ? " · Task: " + focused.taskTitle : " · No shared task linked"}
          </small>
          {focused.checkpoint
            ? checkpointDetailLines(focused.checkpoint, focused.group === "running").map((line) => <small key={line}>{line}</small>)
            : null}
          {focused.planRecovery
            ? planRecoveryDetailLines(focused.planRecovery).map((line) => <small key={line} className="crew-sp-plan-recovery-line" data-plan-recovery={focused.planRecovery?.state}>{line}</small>)
            : null}
          {restoreDetail ? (
            <>
              <small className="crew-sp-restore-detail" data-restore-state={restoreDetail.state}>{restoreStateLine(restoreDetail)}</small>
              {restoreDetail.items.length > 0 ? (
                <small className="crew-sp-restore-detail" data-restore-detail-items="true">
                  Restored items: {restoreDetail.items.map((item) => item.ref + " (" + digestPrefix(item.sourceDigest) + ", " + restoreBytesText(item.bytes) + ")").join(" · ")}
                </small>
              ) : null}
            </>
          ) : null}
          <small>
            Attributable usage: {focused.tokens !== null ? formatCount(focused.tokens) + " tokens" : "Unknown"} · Context: {focused.contextPercent !== null ? focused.contextPercent + "%" : "Unknown"}
            {" · "}
            {focused.verifiedResult === true
              ? "Verified for candidate " + (focused.candidateRevision ? focused.candidateRevision.slice(0, 7) : "Unknown")
              : focused.verifiedResult === false
                ? "Not verified for the current candidate"
                : "Verification unknown for this worker"}
          </small>
          <WorkerRunDetail
            row={focused}
            sessionPolicy={policy}
            goalActive={goalActive}
            onContinue={() => continueWorker(focused)}
            continuing={continuingId === focused.worker.bot_id}
          />
          <WorkerProgressStats row={focused} />
          <small>
            {focused.lastKnownAt
              ? "Last known " + (shortClock(focused.lastKnownAt) ?? "Unknown")
              : focused.lastActivityAt
                ? "Last activity " + (shortClock(focused.lastActivityAt) ?? "Unknown")
                : "Last known Unknown"}
          </small>
          {focused.plan.length > 0 ? (
            <small>
              Worker to-dos: {todoSummary(focused.plan)}
              {focused.planRevision !== null ? " · revision " + focused.planRevision : ""}
              {focused.planUpdatedAt ? " · updated " + (shortClock(focused.planUpdatedAt) ?? "Unknown") : ""}
              {" · own plan only, never the Chief's checklist"}
            </small>
          ) : (
            <small>Worker to-dos: none reported yet.</small>
          )}
          {focused.approvalId ? <small>Waiting on approval · {focused.approvalId}</small> : null}
          {focused.questionId ? <small>Waiting on an answer · {focused.questionId}</small> : null}
          {focused.failureEventId ? <small>Latest failure event · {focused.failureEventId}</small> : null}
          {focused.worker.context ? (
            <small>
              Context: {(focused.worker.context.sources ?? []).length} source{(focused.worker.context.sources ?? []).length === 1 ? "" : "s"}
              {" · "}instructions {focused.worker.context.instructions_complete ? "complete" : "partial"}
              {" · assembled " + (shortClock(focused.worker.context.at) ?? "Unknown")}
              {focused.worker.context.context_sent === false ? " · context not sent" : ""}
              {focused.worker.context.after_compaction ? " · restored after compaction" : ""}
              {(focused.worker.context.omitted ?? []).length > 0 ? " · " + (focused.worker.context.omitted ?? []).length + " omitted" : ""}
              {" · open Explain execution for sources, byte counts and evidence"}
            </small>
          ) : null}
          <small>
            Session cumulative tokens are the worker session's total, never the cost of one attempt. Other workers' usage stays Unknown.
          </small>
        </div>
      ) : null}
    </>
  );
}
