import type { CrewGoal } from "../../../generated/CrewGoal";
import {
  PARALLEL_UNIT_LABELS,
  formatOverlapDuration,
  summarizeGoalParallelism,
  type ParallelUnitState,
} from "./goalOverlap";
import { goalTime } from "./goalRows";

const STATE_ORDER: readonly ParallelUnitState[] = [
  "executing",
  "waiting",
  "queued",
  "failed",
  "verified",
  "unknown",
];

export function CrewGoalSummary({ goal }: { goal: CrewGoal }) {
  const updatedMs = Date.parse(goal.updated_at);
  const liveNow = goal.state === "active" || goal.state === "paused"
    ? Math.max(Date.now(), Number.isFinite(updatedMs) ? updatedMs : 0)
    : undefined;
  const summary = summarizeGoalParallelism(goal, liveNow);
  const goalSummary = goal.summary?.trim() || null;
  const showGoalSummary = Boolean(goalSummary && goalSummary !== summary.detail);
  const hasVerifiers = summary.reviewerCount > 0 || summary.qaCount > 0;
  const hasDisclosure = summary.totalWriterAttempts > 0 || summary.verification.length > 0;
  const activeStates = STATE_ORDER.filter((state) => summary.stateCounts[state] > 0);
  const overlapPill =
    summary.mode === "interrupted"
      ? { state: "failed" as const, overlapState: "interrupted", label: "Interrupted" }
      : summary.incompleteTiming
        ? { state: "unknown" as const, overlapState: "omitted", label: "Timing omitted" }
        : summary.overlapMs !== null && summary.overlapMs > 0
          ? { state: "executing" as const, overlapState: "active", label: "Overlap " + formatOverlapDuration(summary.overlapMs) }
          : { state: undefined, overlapState: "none", label: "No overlap" };

  return (
    <div className="cg-sum-box">
      <div
        className="cg-overlap-strip"
        role="status"
        aria-label="Parallel run overlap and blocker summary"
        data-parallel-summary={summary.mode}
        data-overlap-source="actual-events"
      >
        <div className="cg-overlap-row">
          <b>
            {summary.activeExecutingCount > 1
              ? `${summary.activeExecutingCount} executing in parallel`
              : summary.activeExecutingCount === 1
                ? "1 executing"
                : summary.mode === "parallel"
                  ? `${summary.distinctWriters} ran in parallel`
                  : "0 executing"}
          </b>
          {summary.waitingCount > 0 && (
            <span className="cg-state-pill" data-parallel-state="waiting">
              {summary.waitingCount} waiting
            </span>
          )}
          {summary.queuedCount > 0 && (
            <span className="cg-state-pill" data-parallel-state="queued">
              {summary.queuedCount} queued
            </span>
          )}
          <span
            className="cg-state-pill"
            data-parallel-state={overlapPill.state}
            data-overlap-state={overlapPill.overlapState}
          >
            {overlapPill.label}
          </span>
        </div>
        {summary.overlapWindow && (
          <span className="cg-overlap-window">
            {summary.overlapWindow.windowCount > 1
              ? `${summary.overlapWindow.windowCount} windows within `
              : null}
            <code>{goalTime(summary.overlapWindow.startIso)}–{goalTime(summary.overlapWindow.endIso)}</code>
            {" · actual events only"}
          </span>
        )}
      </div>

      <div className="cg-sum-head">
        <h3>{summary.headline}</h3>
        {summary.badge && (
          <span className="cg-sum-badge" data-tone={summary.badgeTone ?? "neutral"}>
            {summary.badge}
          </span>
        )}
      </div>

      {summary.detail && <p className="cg-sum-copy">{summary.detail}</p>}
      {showGoalSummary && <p className="cg-sum-copy">{goalSummary}</p>}
      {(summary.interruptedCount > 0 || summary.recoveredCount > 0) && (
        <p className="cg-sum-copy" data-recovery-summary="true">
          {summary.interruptedCount > 0
            ? `${summary.interruptedCount} interrupted · recorded changes and receipts kept.`
            : null}
          {summary.interruptedCount > 0 && summary.recoveredCount > 0 ? " " : null}
          {summary.recoveredCount > 0
            ? `${summary.recoveredCount} recovered after restart or retry.`
            : null}
        </p>
      )}

      {activeStates.length > 0 && (
        <div className="cg-state-strip" role="group" aria-label="Parallel run unit states">
          {activeStates.map((state) => (
            <span key={state} className="cg-state-pill" data-parallel-state={state}>
              {summary.stateCounts[state]} {PARALLEL_UNIT_LABELS[state]}
            </span>
          ))}
        </div>
      )}

      {summary.dependencyChains.length > 0 && (
        <div className="cg-dep-card" data-dependency-chain="true">
          <div className="cg-dep-head">
            <b>Dependency chain</b>
            <span className="cg-role-note">Explicit depends_on prerequisites</span>
          </div>
          {summary.dependencyChains.map((chain, chainIndex) => (
            <div className="cg-dep-chain" key={chain.map((n) => n.id).join("->") + ":" + chainIndex} aria-label="Dependency chain">
              {chain.map((node, idx) => (
                <span className="cg-dep-step" key={node.id + ":" + idx}>
                  {idx > 0 && <span className="cg-dep-arrow" aria-hidden="true">→</span>}
                  <span
                    className="cg-state-pill"
                    data-parallel-state={node.cycle ? "failed" : node.state}
                    data-dependency-cycle={node.cycle ? "true" : undefined}
                  >
                    {node.title}
                    {node.owner ? ` · ${node.owner}` : ""}
                    {` (${node.stateLabel})`}
                  </span>
                </span>
              ))}
            </div>
          ))}
        </div>
      )}

      <div className="cg-role-bar" role="group" aria-label="Role counts">
        <div className="cg-role-pills">
          <span className="cg-role-pill" data-role="writer">
            <span className="cg-role-dot" aria-hidden="true" />
            {summary.distinctWriters === 1 ? "1 active writer" : `${summary.distinctWriters} active writers`}
          </span>
          {hasVerifiers && <span className="cg-role-sep" aria-hidden="true" />}
          {summary.reviewerCount > 0 && (
            <span className="cg-role-pill">
              {summary.reviewerCount === 1 ? "1 Reviewer" : `${summary.reviewerCount} Reviewers`}
            </span>
          )}
          {summary.qaCount > 0 && (
            <span className="cg-role-pill">{summary.qaCount} QA</span>
          )}
        </div>
        <span className="cg-role-note">Queue time excluded</span>
      </div>

      {hasDisclosure && (
        <details className="cg-disc">
          <summary
            className="cg-disc-sum"
            onKeyDown={(event) => {
              if (!event.repeat && (event.key === "Enter" || event.key === " ")) {
                event.preventDefault();
                event.currentTarget.click();
              }
            }}
          >
            <span className="cg-disc-title">
              <span className="cg-tri" aria-hidden="true">▸</span>
              <span>Attempts ({summary.totalWriterAttempts})</span>
            </span>
            <span className="cg-disc-meta">Current evidence + superseded history</span>
          </summary>

          <div className="cg-disc-body">
            {summary.attemptGroups.map((group) => (
              <div className="cg-att-group" key={group.stepId}>
                <div className="cg-att-row">
                  <div className="cg-att-main">
                    <span className="cg-att-num">Attempt {group.primary.attemptNumber}</span>
                    {group.primary.shortSha && <code className="cg-sha">{group.primary.shortSha}</code>}
                    <span className="cg-att-bot">{group.primary.botName}</span>
                    <span className="cg-att-title">{group.primary.stepTitle}</span>
                  </div>
                  <div className="cg-att-pills">
                    <span className="cg-att-pill" data-state={group.primary.state}>
                      {group.primary.stateLabel}
                    </span>
                    {!group.primary.superseded && group.primary.state === "succeeded" && (
                      <span
                        className="cg-state-pill"
                        data-parallel-state={group.primary.parallelState}
                        data-evidence-state={group.primary.hasEvidence ? "verified" : "unknown"}
                      >
                        {group.primary.parallelStateLabel}
                      </span>
                    )}
                  </div>
                </div>

                {group.prior.map((sub) => (
                  <div className="cg-att-sub" key={sub.taskId}>
                    <div className="cg-att-main">
                      <span className="cg-sub-arrow" aria-hidden="true">↳</span>
                      <span className="cg-att-num">Attempt {sub.attemptNumber}</span>
                      {sub.shortSha && <code className="cg-sha cg-sha-muted">{sub.shortSha}</code>}
                      {sub.reason && <span className="cg-att-reason">{sub.reason}</span>}
                    </div>
                    {sub.superseded ? (
                      <span className="cg-sup-pill">Superseded</span>
                    ) : (
                      <span className="cg-att-pill" data-state={sub.state}>{sub.stateLabel}</span>
                    )}
                  </div>
                ))}
              </div>
            ))}

            {summary.verification.length > 0 && (
              <div className="cg-ver-group">
                <div className="cg-ver-head">
                  <strong>Verification</strong>
                  <span className="cg-ver-note-wide">Counted separately from writers</span>
                  <span className="cg-ver-note-narrow">Separate</span>
                </div>
                {summary.verification.map((item) => {
                  const showBotName =
                    Boolean(item.botName.trim()) &&
                    item.botName.trim().toLowerCase() !== item.roleLabel.trim().toLowerCase();
                  return (
                    <div className="cg-ver-row" key={item.stepId}>
                      <div className="cg-att-main">
                        <span className="cg-ver-role">{item.roleLabel}</span>
                        {showBotName && <span className="cg-att-bot">{item.botName}</span>}
                        <span className="cg-att-title">{item.stepTitle}</span>
                      </div>
                      <div className="cg-att-pills">
                        <span className="cg-att-pill" data-state={item.state}>
                          {item.stateLabel}
                        </span>
                        {item.state === "succeeded" && (
                          <span
                            className="cg-state-pill"
                            data-parallel-state={item.parallelState}
                            data-evidence-state={item.hasEvidence ? "verified" : "unknown"}
                          >
                            {item.parallelStateLabel}
                          </span>
                        )}
                      </div>
                    </div>
                  );
                })}
              </div>
            )}

            <p className="cg-calm-note">
              Overlap computed from union of intervals with at least 2 distinct active writers; superseded attempts stay in history.
            </p>
          </div>
        </details>
      )}
    </div>
  );
}
