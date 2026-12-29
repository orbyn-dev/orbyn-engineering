import { useId, useRef, useState } from "react";
import type { CrewPolicyRead } from "../../../../generated/CrewPolicyRead";
import { useUi } from "../../../../product/state/ui";
import { PARALLEL_UNIT_LABELS, clearLiveHumanStop, type ParallelUnitState } from "../../../crew";
import { newClientMessageId } from "../direct/directModel";
import { postDirectBotMessage } from "./sessionViewApi";
import { todoSummary } from "../todos/ToDoDock";
import {
  checkpointDetailLines,
  checkpointWorkerLine,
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

function isRestartInterruptedWorker(row: WorkerRow): boolean {
  return row.group !== "running" && (row.worker.stop_code ?? "") === "restart_interrupted";
}

function workerParallelState(row: WorkerRow): ParallelUnitState {
  if (row.group === "running") return "executing";
  if (isRestartInterruptedWorker(row)) return "waiting";
  if (row.group === "waiting") return "waiting";
  const stopCode = row.worker.stop_code ?? "";
  if (row.failureEventId || stopCode === "failed") return "failed";
  if (row.group === "attention") return "waiting";
  if (row.verifiedResult === true) return "verified";
  return "unknown";
}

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
/** Worker rows: attention, then running, waiting and settled; a click expands the worker's details and actions. */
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
  const [expandedId, setExpandedId] = useState<string | null>(null);
  const detailBaseId = useId();
  const listRef = useRef<HTMLDivElement>(null);
  const [continuingId, setContinuingId] = useState<string | null>(null);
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
      <div ref={listRef} className="crew-sp-rows" role="list" aria-label="Workers">
        {rows.map((row, index) => {
          const id = row.worker.bot_id;
          // A worker can appear twice (running and settled attempts of the same bot), so the
          // disclosure key names the worker's session/attempt, not only its bot id.
          const rowKey = row.worker.worker_thread_id ?? (row.worker.bot_id + ":" + (row.worker.task_id ?? ""));
          const expanded = expandedId === rowKey;
          const detailId = detailBaseId + "-" + rowKey.replace(/[^A-Za-z0-9_-]/g, "_");
          const restore = restoreSummaryOf(row.worker);
          const restoreDetail = restore;
          const restartInterrupted = isRestartInterruptedWorker(row);
          const unitState = workerParallelState(row);
          const unitLabel = restartInterrupted ? "Held · Restart interrupted" : PARALLEL_UNIT_LABELS[unitState];
          const rowTone = unitState === "failed" ? "bad" : restartInterrupted ? "wait" : (GROUP_TONE[row.group] ?? "muted");
          const rowPillLabel = restartInterrupted ? "Held" : workerGroupLabel(row.group);
          return (
            <div key={rowKey} role="listitem" className={expanded ? "crew-sp-worker is-expanded" : "crew-sp-worker"} data-worker-state={unitState}>
              <button
                type="button"
                className="crew-sp-row"
                aria-label={row.name + " · " + rowDetail(row) + (row.checkpoint ? " · " + checkpointWorkerLine(row.checkpoint) : "") + (row.planRecovery ? " · " + planRecoveryRowLine(row.planRecovery) : "") + (restore ? " · " + restoreStateLine(restore) : "")}
                aria-expanded={expanded}
                aria-controls={expanded ? detailId : undefined}
                onClick={() => setExpandedId((current) => (current === rowKey ? null : rowKey))}
                onKeyDown={(event) => {
                  if (event.key === "Escape" && expanded) {
                    event.preventDefault();
                    event.stopPropagation();
                    setExpandedId(null);
                    return;
                  }
                  if (event.key !== "ArrowDown" && event.key !== "ArrowUp" && event.key !== "Home" && event.key !== "End") return;
                  const buttons = listRef.current?.querySelectorAll<HTMLButtonElement>("button.crew-sp-row");
                  if (!buttons || buttons.length === 0) return;
                  event.preventDefault();
                  const next =
                    event.key === "Home"
                      ? 0
                      : event.key === "End"
                        ? buttons.length - 1
                        : (index + (event.key === "ArrowDown" ? 1 : -1) + buttons.length) % buttons.length;
                  buttons[next]?.focus();
                }}
              >
                <span className={"crew-sp-dot " + rowTone} aria-hidden="true" />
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
                  <span className={"crew-sp-pill " + rowTone}>{rowPillLabel}</span>
                  <span className="crew-sp-row-chev" aria-hidden="true">{expanded ? "⌄" : "›"}</span>
                </span>
              </button>
              {expanded ? (
                <div
                  id={detailId}
                  className="crew-sp-detail-card"
                  role="note"
                  aria-label={"Details for " + row.name}
                  data-session-progress={row.progress ? "present" : "absent"}
                  onKeyDown={(event) => {
                    if (event.key === "Escape") {
                      event.preventDefault();
                      event.stopPropagation();
                      setExpandedId(null);
                      listRef.current?.querySelectorAll<HTMLButtonElement>("button.crew-sp-row")[index]?.focus();
                    }
                  }}
                >
                  <div className="crew-sp-detail-head">
                    <b>{row.name}</b>
                    <span className="crew-sp-pstate" data-parallel-state={unitState}>
                      {unitLabel}
                    </span>
                  </div>
                  {row.group === "running" ? (
                    <small className="crew-sp-stop-scope" data-stop-scope="worker">
                      Stop scope: open this worker’s conversation to stop {row.name} only — other parallel workers keep running.
                    </small>
                  ) : null}
                  <small>
                    {row.attemptNumber !== null ? "Attempt " + row.attemptNumber : "Attempt Unknown"}
                    {row.attemptId ? " · " + row.attemptId : ""}
                    {" · "}Permission mode: {row.modeLabel ?? "Unknown"} · Elapsed: {row.elapsed ?? "Unknown"}
                  </small>
                  <small>
                    Activity: {row.activity}
                    {row.taskTitle ? " · Task: " + row.taskTitle : " · No shared task linked"}
                  </small>
                  {row.checkpoint
                    ? checkpointDetailLines(row.checkpoint, row.group === "running").map((line) => <small key={line}>{line}</small>)
                    : null}
                  {row.planRecovery
                    ? planRecoveryDetailLines(row.planRecovery).map((line) => <small key={line} className="crew-sp-plan-recovery-line" data-plan-recovery={row.planRecovery?.state}>{line}</small>)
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
                    {row.verifiedResult === true
                      ? "Verified for candidate " + (row.candidateRevision ? row.candidateRevision.slice(0, 7) : "Unknown")
                      : row.verifiedResult === false
                        ? "Not verified for the current candidate"
                        : "Verification unknown for this worker"}
                  </small>
                  <WorkerRunDetail
                    row={row}
                    sessionPolicy={policy}
                    goalActive={goalActive}
                    onContinue={() => continueWorker(row)}
                    continuing={continuingId === row.worker.bot_id}
                  />
                  <WorkerProgressStats row={row} />
                  {row.plan.length > 0 ? (
                    <small>
                      Worker to-dos: {todoSummary(row.plan)}
                      {row.planRevision !== null ? " · revision " + row.planRevision : ""}
                      {row.planUpdatedAt ? " · updated " + (shortClock(row.planUpdatedAt) ?? "Unknown") : ""}
                      {" · own plan only, never the Chief's checklist"}
                    </small>
                  ) : (
                    <small>Worker to-dos: none reported yet.</small>
                  )}
                  {row.approvalId ? <small>Waiting on approval · {row.approvalId}</small> : null}
                  {row.questionId ? <small>Waiting on an answer · {row.questionId}</small> : null}
                  {row.failureEventId ? <small>Latest failure event · {row.failureEventId}</small> : null}
                  {row.worker.context ? (
                    <small>
                      Context: {(row.worker.context.sources ?? []).length} source{(row.worker.context.sources ?? []).length === 1 ? "" : "s"}
                      {" · "}instructions {row.worker.context.instructions_complete ? "complete" : "partial"}
                      {" · assembled " + (shortClock(row.worker.context.at) ?? "Unknown")}
                      {row.worker.context.context_sent === false ? " · context not sent" : ""}
                      {row.worker.context.after_compaction ? " · restored after compaction" : ""}
                      {(row.worker.context.omitted ?? []).length > 0 ? " · " + (row.worker.context.omitted ?? []).length + " omitted" : ""}
                      {" · open Explain execution for sources, byte counts and evidence"}
                    </small>
                  ) : null}
                  <div className="crew-sp-detail-actions">
                    <button type="button" className="crew-sp-link" onClick={() => onOpenBot(id)}>Open conversation</button>
                  </div>
                </div>
              ) : null}
              {threadId ? (
                <div className="crew-sp-restore">
                  <RestoreContextAction threadId={threadId} worker={row.worker} trusted={trusted} onChanged={onRefresh} />
                </div>
              ) : null}
            </div>
          );
        })}
      </div>
    </>
  );
}
