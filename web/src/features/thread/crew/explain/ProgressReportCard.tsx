import type { ProgressReport } from "./progressReport";
import "./progressReport.css";

const CHECK_TONE: Record<string, string> = { passed: "good", failed: "bad", unknown: "muted" };
const BLOCKER_TONE: Record<string, string> = { approval: "wait", question: "wait", failure: "bad", context: "wait" };
const PLAN_TONE: Record<string, string> = { added: "info", changed: "wait", removed: "muted", reordered: "muted" };

/**
 * Compact "Since previous checkpoint" card for long worker runs. Derived only from the loaded
 * transcript, events, checkpoints and question rows (no backend wait, no run interruption, no
 * second board): tools run, files changed, checks/evidence, blockers/waits, worker plan changes
 * and the time span. Missing or unloaded data reads Unknown; counts are never fabricated.
 */
export function ProgressReportCard({ report }: { report: ProgressReport }) {
  if (!report.hasCheckpoint) {
    return (
      <section className="crew-pr" aria-label="Progress report since previous checkpoint">
        <div className="crew-pr-head">
          <b>Since previous checkpoint</b>
          <span className="crew-pr-chip">Loaded records only</span>
        </div>
        <p className="crew-pr-note">
          <b>No prior committed checkpoint.</b> A committed compaction checkpoint is the only checkpoint counted here, and none is recorded in the loaded events yet; there is nothing to report since one.
        </p>
        <p className="crew-pr-note">
          This card reads this worker's loaded transcript and events only: it never interrupts the run and is not a second board. Records that are not loaded stay Unknown.
        </p>
      </section>
    );
  }
  if (report.emptySince) {
    return (
      <section className="crew-pr" aria-label="Progress report since previous checkpoint">
        <div className="crew-pr-head">
          <b>Since previous checkpoint</b>
          <span className="crew-pr-chip">Loaded records only</span>
        </div>
        <p className="crew-pr-sub">
          Previous committed checkpoint {report.checkpoint?.clock ?? "Unknown"}
          {report.checkpoint?.tokens ? " · " + report.checkpoint.tokens : ""}
        </p>
        <p className="crew-pr-note">
          <b>No loaded activity follows the checkpoint at {report.checkpoint?.clock ?? "Unknown"} yet.</b> There is nothing to show since it; activity not in the loaded records stays Unknown. This report never interrupts the run and is not a second board.
        </p>
      </section>
    );
  }
  return (
    <section className="crew-pr" aria-label="Progress report since previous checkpoint">
      <div className="crew-pr-head">
        <b>Since previous checkpoint</b>
        <span className="crew-pr-chip">Loaded records only</span>
      </div>
      <p className="crew-pr-sub">
        Previous committed checkpoint {report.checkpoint?.clock ?? "Unknown"}
        {report.checkpoint?.tokens ? " · " + report.checkpoint.tokens : ""}
        {report.timeSpan ? " · " + report.timeSpan : ""}
      </p>

      <div className="crew-pr-section">
        <div className="crew-pr-label">Tools run</div>
        {report.tools.total === 0 ? (
          <p className="crew-pr-note">No tool calls recorded since the checkpoint in the loaded events.</p>
        ) : (
          <>
            <div className="crew-pr-value">{report.tools.total} call{report.tools.total === 1 ? "" : "s"}</div>
            <div className="crew-pr-chips">
              {report.tools.groups.map((group) => (
                <span key={group.kind} className="crew-pr-chip">{group.label} {group.count}</span>
              ))}
            </div>
          </>
        )}
      </div>

      <div className="crew-pr-section">
        <div className="crew-pr-label">Files changed</div>
        {report.files.rows.length > 0 ? (
          <ul className="crew-pr-list" aria-label="Changed files since previous checkpoint">
            {report.files.rows.map((file) => (
              <li key={file.path} className="crew-pr-file">
                <code className="crew-pr-path">{file.path}</code>
                {file.detail ? <span className="crew-pr-meta">{file.detail}</span> : null}
              </li>
            ))}
          </ul>
        ) : (
          <div className="crew-pr-value unknown">Unknown</div>
        )}
        {report.files.note ? <p className="crew-pr-note">{report.files.note}</p> : null}
      </div>

      <div className="crew-pr-section">
        <div className="crew-pr-label">Checks and evidence</div>
        {report.checks.rows.length > 0 ? (
          <>
            <div className="crew-pr-value">
              {[
                report.checks.passed > 0 ? report.checks.passed + " passed" : null,
                report.checks.failed > 0 ? report.checks.failed + " failed" : null,
                report.checks.unknown > 0 ? report.checks.unknown + " unknown" : null,
              ].filter(Boolean).join(" · ")}
            </div>
            <ul className="crew-pr-list" aria-label="Checks since previous checkpoint">
              {report.checks.rows.map((check) => (
                <li key={check.key} className="crew-pr-check">
                  <span className={"crew-pr-pill " + (CHECK_TONE[check.status] ?? "muted")}>{check.statusLabel}</span>
                  <span className="crew-pr-check-label">{check.label}</span>
                  {check.clock ? <span className="crew-pr-meta">{check.clock}</span> : null}
                  {check.note ? <small className="crew-pr-muted">{check.note}</small> : null}
                </li>
              ))}
            </ul>
          </>
        ) : (
          <p className="crew-pr-note">No check result arrived since the previous checkpoint in the loaded records. Checks run outside the loaded transcript stay Unknown.</p>
        )}
        {report.checks.failedCalls.length > 0 ? (
          <p className="crew-pr-note">
            Failed tool call{report.checks.failedCalls.length === 1 ? "" : "s"} ({report.checks.failedCalls.length}): {report.checks.failedCalls.map((call) => call.label).join(", ")}.
            {report.checks.rows.length === 0 ? " These are not check results; no check outcome is claimed." : ""}
          </p>
        ) : null}
      </div>

      <div className="crew-pr-section">
        <div className="crew-pr-label">Blockers and waits</div>
        {report.blockers.rows.length > 0 ? (
          <ul className="crew-pr-list" aria-label="Blockers since previous checkpoint">
            {report.blockers.rows.map((row) => (
              <li key={row.key} className="crew-pr-blocker">
                <span className={"crew-pr-pill " + (BLOCKER_TONE[row.kind] ?? "muted")}>{row.kindLabel}</span>
                <span className="crew-pr-blocker-label">{row.label}</span>
                {row.clock ? <span className="crew-pr-meta">{row.clock}</span> : null}
              </li>
            ))}
          </ul>
        ) : report.blockers.unknowns.length === 0 ? (
          <p className="crew-pr-note">No blocker or wait observed in the loaded records since the previous checkpoint.</p>
        ) : null}
        {report.blockers.unknowns.map((unknown) => <p key={unknown} className="crew-pr-note">{unknown}</p>)}
        {report.blockers.truncated > 0 ? (
          <p className="crew-pr-note">+{report.blockers.truncated} more blocker{report.blockers.truncated === 1 ? "" : "s"} not shown.</p>
        ) : null}
      </div>

      <div className="crew-pr-section">
        <div className="crew-pr-label">Worker plan changes</div>
        <div className={"crew-pr-value" + (report.plan.state === "unknown" ? " unknown" : "")}>{report.plan.summary}</div>
        {report.plan.rows.length > 0 ? (
          <ul className="crew-pr-list" aria-label="Worker plan changes since previous checkpoint">
            {report.plan.rows.map((row) => (
              <li key={row.key} className="crew-pr-plan-row">
                <span className={"crew-pr-pill " + (PLAN_TONE[row.kind] ?? "muted")}>{row.kindLabel}</span>
                <span className="crew-pr-plan-text">{row.text}</span>
                {row.detail ? <small className="crew-pr-muted">{row.detail}</small> : null}
              </li>
            ))}
          </ul>
        ) : null}
        {report.plan.truncated > 0 ? (
          <p className="crew-pr-note">+{report.plan.truncated} more plan change{report.plan.truncated === 1 ? "" : "s"} not shown.</p>
        ) : null}
        {report.plan.currentSummary ? <p className="crew-pr-note">Latest worker plan: {report.plan.currentSummary}.</p> : null}
        <p className="crew-pr-note">Bot-local to-dos only; not the Chief's checklist or the shared task board.</p>
      </div>

      <p className="crew-pr-note">
        Read from this worker's loaded transcript, events and checkpoints only; it never interrupts the run and is not a second board. Records that are not loaded stay Unknown, and missing counts are never filled in.
      </p>
    </section>
  );
}
