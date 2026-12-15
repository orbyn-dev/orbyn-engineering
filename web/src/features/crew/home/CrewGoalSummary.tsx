import type { CrewGoal } from "../../../generated/CrewGoal";
import { summarizeGoalParallelism } from "./goalOverlap";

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

  return (
    <div className="cg-sum-box">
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
                  <span className="cg-att-pill" data-state={group.primary.state}>
                    {group.primary.stateLabel}
                  </span>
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
                      <span className="cg-att-pill" data-state={item.state}>
                        {item.stateLabel}
                      </span>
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
