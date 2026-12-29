import { useId, useState, type JSX } from "react";
import type { CrewContinuityState } from "../../../generated/CrewContinuityState";
import type { CrewFallbackPolicy } from "../../../generated/CrewFallbackPolicy";
import type { CrewProviderHold } from "../../../generated/CrewProviderHold";
import type { CrewWorkerCheckpoint } from "../../../generated/CrewWorkerCheckpoint";
import type { FallbackPolicyMode } from "../../../generated/FallbackPolicyMode";
import type { ProviderHoldReason } from "../../../generated/ProviderHoldReason";
import "./nextgen.css";

export interface ContinuityCardProps {
  state: CrewContinuityState;
  bots?: string[];
  onSelectMode?: (mode: FallbackPolicyMode, policy?: CrewFallbackPolicy, botId?: string) => void;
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

function CheckpointDetail({ checkpoint }: { checkpoint: CrewWorkerCheckpoint }): JSX.Element {
  const list = (title: string, items: string[]) => (
    <div className="cng-stack">
      <strong className="cng-lead">{title}</strong>
      {items.length > 0 ? (
        <ul className="cng-list" aria-label={title}>
          {items.map((item, index) => (
            <li key={`${title}-${index}`} className="cng-item">
              <span>{item}</span>
            </li>
          ))}
        </ul>
      ) : (
        <p className="cng-muted">None recorded.</p>
      )}
    </div>
  );
  return (
    <div className="cng-stack" role="region" aria-label="Checkpoint details">
      {list("Completed steps", checkpoint.completedSteps)}
      {list("Changed files", checkpoint.changedFiles)}
      {list("Remaining tasks", checkpoint.remainingTasks)}
      {list("Assumptions", checkpoint.assumptions)}
      {list("Verified evidence", checkpoint.verifiedEvidence)}
    </div>
  );
}

/** Pass 614 (`crew-continuity-fallback`): Continuity pause & explicit Authorized fallback policy. */
export function ContinuityCard({
  state,
  bots = [],
  onSelectMode,
  onResumeCheckpoint,
  onAbandonCheckpoint,
  onInspectCheckpoint,
  onClearHold,
  disabled = false,
}: ContinuityCardProps): JSX.Element {
  const radioName = useId();
  const [inspected, setInspected] = useState<string | null>(null);
  const primaryPolicy = state.policies[0];
  const [botId, setBotId] = useState(primaryPolicy?.botId ?? bots[0] ?? "");
  const selectedPolicy = state.policies.find((policy) => policy.botId === botId);
  const currentMode: FallbackPolicyMode = selectedPolicy?.mode ?? "strict";
  const hasTargets = (selectedPolicy?.orderedTargets.length ?? 0) > 0;
  const pausedCheckpoints = state.checkpoints.filter((cp) => cp.status === "paused_for_owner");
  const activeHolds = state.activeHolds.filter((hold) => !hold.clearedAt);
  const hasClearedHold = state.activeHolds.some((hold) => Boolean(hold.clearedAt));

  return (
    <section className="cng-section" aria-label="Continuity and fallback policy">
      {pausedCheckpoints.map((checkpoint) => {
        const open = inspected === checkpoint.id;
        return (
          <div key={checkpoint.id} className="cng-card cng-card-amber" role="status" aria-label="Continuity pause">
            <div className="cng-line">
              <h3 className="cng-title">Continuity paused · Pause for owner</h3>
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
                aria-label={`Resume checkpoint ${checkpoint.id}`}
                disabled={disabled || !onResumeCheckpoint}
                onClick={() => onResumeCheckpoint?.(checkpoint)}
              >
                Resume
              </button>
              <button
                type="button"
                className="cng-btn cng-btn-danger"
                aria-label={`Abandon checkpoint ${checkpoint.id}`}
                disabled={disabled || !onAbandonCheckpoint}
                onClick={() => onAbandonCheckpoint?.(checkpoint)}
              >
                Abandon
              </button>
              <button
                type="button"
                className="cng-btn"
                aria-label={`Inspect checkpoint ${checkpoint.id}`}
                disabled={disabled}
                aria-expanded={open}
                onClick={() => {
                  onInspectCheckpoint?.(checkpoint);
                  setInspected(open ? null : checkpoint.id);
                }}
              >
                Inspect checkpoint
              </button>
            </div>
            {open ? <CheckpointDetail checkpoint={checkpoint} /> : null}
          </div>
        );
      })}

      <div className="cng-card cng-card-surface">
        <div className="cng-line">
          <strong className="cng-lead">Authorized fallback policy</strong>
          <span className="cng-tag">Default: Strict — keeps selected model</span>
        </div>
        <div className="cng-line">
          <label className="cng-row">
            <span>Policy bot</span>
            {bots.length > 0 ? (
              <select className="cng-input" aria-label="Policy bot" value={botId} disabled={disabled}
                onChange={(event) => setBotId(event.target.value)}>
                {bots.map((bot) => <option key={bot} value={bot}>{bot}</option>)}
              </select>
            ) : <span className="cng-mono">{botId || "None selected"}</span>}
          </label>
          <span className="cng-tag cng-tag-muted">{botId ? "Per-bot policy · " + botId : "Per-bot policy"}</span>
        </div>

        <div className="cng-grid2" role="radiogroup" aria-label="Fallback policy mode">
          <label className={`cng-opt${currentMode === "strict" ? " cng-opt-selected" : ""}`}>
            <span className="cng-opt-head">
              <input
                type="radio"
                name={`cng-fb-${radioName}`}
                checked={currentMode === "strict"}
                disabled={disabled}
                onChange={() => onSelectMode?.("strict", selectedPolicy, botId || undefined)}
              />
              Strict — keeps selected model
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
                disabled={disabled || !hasTargets}
                onChange={() => onSelectMode?.("authorized_fallback", selectedPolicy, botId || undefined)}
              />
              Authorized fallback
            </span>
            <span className="cng-muted">
              Opt-in ordered targets before external actions. Still pauses for owner after external side effects.
            </span>
          </label>
        </div>

        {!hasTargets ? (
          <p className="cng-muted">
            Ordered target selection is not designed yet (#3863); Authorized fallback is unavailable until targets exist.
          </p>
        ) : null}

        {selectedPolicy && selectedPolicy.orderedTargets.length > 0 ? (
          <ul className="cng-list" aria-label="Ordered fallback targets">
            {selectedPolicy.orderedTargets.map((target, index) => (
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
                <strong>{selectedPolicy.orderedTargets.length + 1}. Post-external action</strong> ·{" "}
                <span>Pause for owner</span>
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
                    aria-label={`Clear hold: ${hold.provider} ${hold.model}`}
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
