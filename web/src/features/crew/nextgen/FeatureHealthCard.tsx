import type { JSX } from "react";
import type { CrewFeatureHealth } from "../../../generated/CrewFeatureHealth";
import type { CrewMaintenanceState } from "../../../generated/CrewMaintenanceState";
import type { FeatureHealthState } from "../../../generated/FeatureHealthState";
import "./nextgen.css";

export interface FeatureHealthCardProps {
  state: CrewMaintenanceState;
  onToggleWatcher?: (feature: CrewFeatureHealth, enabled: boolean) => void;
  /** One atomic request for the whole list, so a bulk pause cannot race per-row writes. */
  onToggleAllWatchers?: (enabled: boolean) => void;
  onProposeRepair?: (feature: CrewFeatureHealth) => void;
  onViewDecision?: (feature: CrewFeatureHealth) => void;
  disabled?: boolean;
}

const HEALTH_BADGES: Record<FeatureHealthState, { label: string; className: string }> = {
  verified: { label: "Verified", className: "cng-tag" },
  at_risk: { label: "At risk", className: "cng-tag cng-tag-amber" },
  invalidated: { label: "Invalidated", className: "cng-tag cng-tag-red" },
  restored: { label: "Restored", className: "cng-tag" },
};

/** Pass 614 (`crew-feature-health`): Continuous Feature Maintenance with explicit text badges
 *  and reversible watcher pause that preserves all bound decisions and evidence. */
export function FeatureHealthCard({
  state,
  onToggleWatcher,
  onToggleAllWatchers,
  onProposeRepair,
  onViewDecision,
  disabled = false,
}: FeatureHealthCardProps): JSX.Element {
  const pausedFeatures = state.features.filter((feature) => !feature.watcherEnabled);
  const allPaused = state.features.length > 0 && pausedFeatures.length === state.features.length;
  const totalDecisions = state.features.reduce((sum, feature) => sum + feature.boundDecisionIds.length, 0);
  const totalChecks = state.features.reduce((sum, feature) => sum + feature.boundCheckIds.length, 0);

  const toggleAll = (pause: boolean) => {
    if (onToggleAllWatchers) {
      onToggleAllWatchers(!pause);
      return;
    }
    for (const feature of state.features) {
      if (feature.watcherEnabled === pause) {
        onToggleWatcher?.(feature, !pause);
      }
    }
  };

  return (
    <section className="cng-section" aria-label="Continuous Feature Maintenance">
      <div className="cng-card cng-card-surface">
        <div className="cng-line">
          <h3 className="cng-title">Continuous Feature Maintenance</h3>
          {state.features.length > 0 ? (
            <label className="cng-toggle-row">
              <input
                type="checkbox"
                checked={allPaused}
                disabled={disabled || (!onToggleWatcher && !onToggleAllWatchers)}
                onChange={(event) => toggleAll(event.target.checked)}
              />
              Pause watcher
            </label>
          ) : null}
        </div>
        <p className="cng-muted">
          Reversible pause stops scheduled checks while preserving all bound decisions and recorded evidence.
        </p>

        {state.features.length === 0 ? (
          <p className="cng-muted">No maintained features registered for this project yet.</p>
        ) : (
          <ul className="cng-list" aria-label="Maintained features">
            {state.features.map((feature) => {
              const badge = HEALTH_BADGES[feature.healthState];
              const needsRepair = feature.healthState === "at_risk" || feature.healthState === "invalidated";
              return (
                <li key={feature.id} className="cng-item">
                  <div>
                    <strong>{feature.title}</strong>
                    <p className="cng-muted">
                      {feature.boundDecisionIds.length}{" "}
                      {feature.boundDecisionIds.length === 1 ? "bound decision" : "bound decisions"} ·{" "}
                      {feature.boundCheckIds.length}{" "}
                      {feature.boundCheckIds.length === 1 ? "check" : "checks"}
                      {feature.verifiedRevision ? (
                        <>
                          {" "}
                          · rev <span className="cng-mono">{feature.verifiedRevision}</span>
                        </>
                      ) : null}
                    </p>
                  </div>
                  <div className="cng-row">
                    <span className={badge.className}>{badge.label}</span>
                    {onToggleWatcher ? (
                      <button
                        type="button"
                        className="cng-btn"
                        disabled={disabled}
                        onClick={() => onToggleWatcher(feature, !feature.watcherEnabled)}
                      >
                        {feature.watcherEnabled ? "Pause watcher" : "Resume watcher"}
                      </button>
                    ) : null}
                    {needsRepair && onProposeRepair ? (
                      <button
                        type="button"
                        className={feature.healthState === "invalidated" ? "cng-btn cng-btn-primary" : "cng-btn"}
                        disabled={disabled}
                        onClick={() => onProposeRepair(feature)}
                      >
                        Propose bounded repair
                      </button>
                    ) : null}
                    {feature.boundDecisionIds.length > 0 && onViewDecision ? (
                      <button
                        type="button"
                        className="cng-btn cng-btn-quiet"
                        disabled={disabled}
                        onClick={() => onViewDecision(feature)}
                      >
                        View bound decision
                      </button>
                    ) : null}
                  </div>
                </li>
              );
            })}
          </ul>
        )}
      </div>

      {pausedFeatures.length > 0 ? (
        <div className="cng-card" role="status" aria-label="Watcher paused">
          <div className="cng-line">
            <strong>Watcher paused · Evidence preserved</strong>
            {onToggleWatcher || onToggleAllWatchers ? (
              <button
                type="button"
                className="cng-btn"
                disabled={disabled}
                onClick={() => toggleAll(false)}
              >
                Resume watcher
              </button>
            ) : null}
          </div>
          <p className="cng-muted">
            {totalDecisions} bound {totalDecisions === 1 ? "decision" : "decisions"} and {totalChecks} check{" "}
            {totalChecks === 1 ? "record" : "records"} remain intact on this device while paused.
          </p>
        </div>
      ) : null}
    </section>
  );
}
