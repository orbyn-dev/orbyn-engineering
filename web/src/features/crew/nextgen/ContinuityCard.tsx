import { useId, type JSX } from "react";
import type { CrewContinuityState } from "../../../generated/CrewContinuityState";
import type { CrewFallbackPolicy } from "../../../generated/CrewFallbackPolicy";
import type { CrewProviderHold } from "../../../generated/CrewProviderHold";
import type { CrewWorkerCheckpoint } from "../../../generated/CrewWorkerCheckpoint";
import type { FallbackPolicyMode } from "../../../generated/FallbackPolicyMode";
import type { ProviderHoldReason } from "../../../generated/ProviderHoldReason";
import "./nextgen.css";

export interface ContinuityCardProps {
  state: CrewContinuityState;
  onSelectMode?: (mode: FallbackPolicyMode, policy?: CrewFallbackPolicy) => void;
  onResumeCheckpoint?: (checkpoint: CrewWorkerCheckpoint) => void;
  onAbandonCheckpoint?: (checkpoint: CrewWorkerCheckpoint) => void;
  onInspectCheckpoint?: (checkpoint: CrewWorkerCheckpoint) => void;
  onClearHold?: (hold: CrewProviderHold) => void;
  disabled?: boolean;
}

const HOLD_REASON_LABELS: Record<ProviderHoldReason, string> = {
  quota_exhausted: "Quota exhausted",
  rate_limit: "Rate limit",
  signed_out: "Signed out",
  transient_outage: "Transient outage",
};

/** Pass 614 (`crew-continuity-fallback`): Continuity pause & explicit Authorized fallback policy. */
export function ContinuityCard({
  state,
  onSelectMode,
  onResumeCheckpoint,
  onAbandonCheckpoint,
  onInspectCheckpoint,
  onClearHold,
  disabled = false,
}: ContinuityCardProps): JSX.Element {
  const radioName = useId();
  const primaryPolicy = state.policies[0];
  const currentMode: FallbackPolicyMode = primaryPolicy?.mode ?? "strict";
  const pausedCheckpoints = state.checkpoints.filter((cp) => cp.status === "paused_for_owner");
  const activeHolds = state.activeHolds.filter((hold) => !hold.clearedAt);
  const hasClearedHold = state.activeHolds.some((hold) => Boolean(hold.clearedAt));

  return (
    <section className="cng-section" aria-label="Continuity and fallback policy">
      {pausedCheckpoints.map((checkpoint) => (
        <div key={checkpoint.id} className="cng-card cng-card-amber" role="status" aria-label="Continuity pause">
          <div className="cng-line">
            <h3 className="cng-title">Continuity paused · PauseForOwner</h3>
            <div className="cng-tags">
              {hasClearedHold ? <span className="cng-tag cng-tag-amber">Persisted hold reset</span> : null}
              {checkpoint.replaySafety === "after_accept" ? (
                <span className="cng-tag cng-tag-muted">After external action</span>
              ) : null}
            </div>
          </div>
          <p className="cng-body">
            {checkpoint.interruptionReason ?? checkpoint.objective} Crew paused at checkpoint{" "}
            <span className="cng-mono">{checkpoint.id}</span> instead of silently swapping models.
          </p>
          <div className="cng-actions">
            <button
              type="button"
              className="cng-btn cng-btn-primary"
              disabled={disabled || !onResumeCheckpoint}
              onClick={() => onResumeCheckpoint?.(checkpoint)}
            >
              Resume
            </button>
            <button
              type="button"
              className="cng-btn cng-btn-danger"
              disabled={disabled || !onAbandonCheckpoint}
              onClick={() => onAbandonCheckpoint?.(checkpoint)}
            >
              Abandon
            </button>
            {onInspectCheckpoint ? (
              <button
                type="button"
                className="cng-btn"
                disabled={disabled}
                onClick={() => onInspectCheckpoint(checkpoint)}
              >
                Inspect checkpoint
              </button>
            ) : null}
          </div>
        </div>
      ))}

      <div className="cng-card cng-card-surface">
        <div className="cng-line">
          <strong className="cng-lead">Authorized fallback policy</strong>
          <span className="cng-tag">Default: Strict (NoSilentModelSwap)</span>
        </div>

        <div className="cng-grid2" role="radiogroup" aria-label="Fallback policy mode">
          <label className={`cng-opt${currentMode === "strict" ? " cng-opt-selected" : ""}`}>
            <span className="cng-opt-head">
              <input
                type="radio"
                name={`cng-fb-${radioName}`}
                checked={currentMode === "strict"}
                disabled={disabled}
                onChange={() => onSelectMode?.("strict", primaryPolicy)}
              />
              Strict (NoSilentModelSwap)
            </span>
            <span className="cng-muted">
              Default. Never swap models silently; pause and ask the owner.
            </span>
          </label>

          <label className={`cng-opt${currentMode === "authorized_fallback" ? " cng-opt-selected" : ""}`}>
            <span className="cng-opt-head">
              <input
                type="radio"
                name={`cng-fb-${radioName}`}
                checked={currentMode === "authorized_fallback"}
                disabled={disabled}
                onChange={() => onSelectMode?.("authorized_fallback", primaryPolicy)}
              />
              Authorized fallback
            </span>
            <span className="cng-muted">
              Opt-in ordered targets before external actions. Still enforces PauseForOwner after external side effects.
            </span>
          </label>
        </div>

        {primaryPolicy && primaryPolicy.orderedTargets.length > 0 ? (
          <ul className="cng-list" aria-label="Ordered fallback targets">
            {primaryPolicy.orderedTargets.map((target, index) => (
              <li key={`${target.provider}-${target.model}-${index}`} className="cng-item">
                <span>
                  <strong>
                    {index + 1}. {index === 0 ? "Primary" : "Fallback target"}
                  </strong>{" "}
                  · <span className="cng-mono">{target.model}</span>
                </span>
                <span className="cng-tag cng-tag-muted">
                  {currentMode === "authorized_fallback" ? target.provider : "Opt-in only"}
                </span>
              </li>
            ))}
            <li className="cng-item">
              <span>
                <strong>{primaryPolicy.orderedTargets.length + 1}. Post-external action</strong> ·{" "}
                <span className="cng-mono">PauseForOwner</span>
              </span>
              <span className="cng-tag cng-tag-amber">Always pauses</span>
            </li>
          </ul>
        ) : null}

        {activeHolds.length > 0 ? (
          <div className="cng-stack">
            <strong className="cng-lead">Active provider holds</strong>
            <ul className="cng-list" aria-label="Active provider holds">
              {activeHolds.map((hold) => (
                <li key={hold.id} className="cng-item">
                  <div className="cng-row">
                    <strong>{hold.provider}</strong>
                    <span className="cng-mono">{hold.model}</span>
                    <span className="cng-tag cng-tag-red">{HOLD_REASON_LABELS[hold.reason]}</span>
                  </div>
                  <button
                    type="button"
                    className="cng-btn"
                    disabled={disabled || !onClearHold}
                    onClick={() => onClearHold?.(hold)}
                  >
                    Clear hold
                  </button>
                </li>
              ))}
            </ul>
          </div>
        ) : null}
      </div>
    </section>
  );
}
