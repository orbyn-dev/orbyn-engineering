import type { JSX } from "react";
import type { AlwaysOnObservation } from "../../../generated/AlwaysOnObservation";
import type { AlwaysOnObservationKind } from "../../../generated/AlwaysOnObservationKind";
import type { AlwaysOnObservationStatus } from "../../../generated/AlwaysOnObservationStatus";
import type { AlwaysOnState } from "../../../generated/AlwaysOnState";
import { formatLocaleTimestamp } from "./ReturnBriefingCard";
import "./nextgen.css";
export interface AlwaysOnCardProps { state: AlwaysOnState; onDismissObservation?: (observation: AlwaysOnObservation) => void; disabled?: boolean; }
const KIND_LABELS: Record<AlwaysOnObservationKind, string> = { ci_failure: "CI failure", issue_triage: "Issue triage", design_drift: "Design drift", dependency_compat: "Dependency compatibility", perf_regression: "Performance regression", flaky_test: "Flaky test", stale_pr: "Stale pull request" };
const STATUS_LABELS: Record<AlwaysOnObservationStatus, string> = { open: "Open", resolved: "Resolved", unknown_coverage: "Unknown coverage", dismissed: "Dismissed" };
const statusClass = (status: AlwaysOnObservationStatus) =>
  status === "open" ? "cng-tag cng-tag-amber" : status === "unknown_coverage" ? "cng-tag cng-tag-red" : "cng-tag cng-tag-muted";

export function AlwaysOnCard({ state, onDismissObservation, disabled = false }: AlwaysOnCardProps): JSX.Element {
  const openCount = state.observations.filter((obs) => obs.status === "open").length;
  return (
    <section className="cng-section" aria-label="Always-On observations and active runners">
      <div className="cng-card cng-card-surface">
        <div className="cng-line"><h3 className="cng-title">Always-On observations</h3><span className="cng-tag cng-tag-muted">{openCount} open {openCount === 1 ? "observation" : "observations"}</span></div>
        {state.observations.length === 0 ? <p className="cng-muted">No observations.</p> : (
          <ul className="cng-list" aria-label="Always-On observations">
            {state.observations.map((obs) => (
              <li key={obs.id} className="cng-item">
                <div className="cng-stack">
                  <div className="cng-row"><strong>{KIND_LABELS[obs.kind]}</strong><span className={statusClass(obs.status)}>{STATUS_LABELS[obs.status]}</span></div>
                  <span>{obs.summary}</span>
                  <span className="cng-muted">
                    <span className="cng-mono">{obs.sourceKey}</span> · revision <span className="cng-mono">{obs.revision}</span> · seen {formatLocaleTimestamp(obs.lastSeenAt)}
                    {obs.affectedDecisionIds.length > 0 ? " · " + obs.affectedDecisionIds.length + " linked " + (obs.affectedDecisionIds.length === 1 ? "decision" : "decisions") : ""}
                  </span>
                  {obs.evidenceUri ? <span className="cng-mono">{obs.evidenceUri}</span> : null}
                </div>
                <button type="button" className="cng-btn" disabled={disabled || obs.status === "dismissed" || !onDismissObservation}
                  aria-label={`${obs.status === "dismissed" ? "Dismissed" : "Dismiss"} ${KIND_LABELS[obs.kind]}: ${obs.summary}`}
                  onClick={() => onDismissObservation?.(obs)}>{obs.status === "dismissed" ? "Dismissed" : "Dismiss"}</button>
              </li>
            ))}
          </ul>
        )}
      </div>
      <div className="cng-card cng-card-surface">
        <div className="cng-line"><h3 className="cng-title">Active runners</h3><span className="cng-tag cng-tag-muted">{state.runnerLeases.length} {state.runnerLeases.length === 1 ? "runner" : "runners"}</span></div>
        {state.runnerLeases.length === 0 ? <p className="cng-muted">No active runners.</p> : (
          <ul className="cng-list" aria-label="Active runners">
            {state.runnerLeases.map((lease) => (
              <li key={lease.projectId + "-" + lease.jobKey} className="cng-item">
                <div className="cng-stack">
                  <div className="cng-row"><strong className="cng-mono">{lease.jobKey}</strong><span className="cng-tag cng-tag-muted">{lease.ownerHost}</span></div>
                  <span className="cng-muted">Started {formatLocaleTimestamp(lease.acquiredAt)} · expires {formatLocaleTimestamp(lease.expiresAt)} · timeout {formatLocaleTimestamp(lease.stuckDeadlineAt)}</span>
                </div>
              </li>
            ))}
          </ul>
        )}
      </div>
    </section>
  );
}
