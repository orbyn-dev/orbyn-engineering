import { useEffect, useRef, useState, type FormEvent, type JSX } from "react";
import type { CrewFeatureHealth } from "../../../generated/CrewFeatureHealth";
import type { CrewMaintenanceState } from "../../../generated/CrewMaintenanceState";
import type { FeatureHealthState } from "../../../generated/FeatureHealthState";
import type { RegisterFeatureHealthRequest } from "../../../generated/RegisterFeatureHealthRequest";
import { AutonomousMaintenancePanel } from "./futures";
import "./nextgen.css";

export interface FeatureHealthCardProps {
  state: CrewMaintenanceState;
  onToggleWatcher?: (feature: CrewFeatureHealth, enabled: boolean) => void;
  /** One atomic request for the whole list, so a bulk pause cannot race per-row writes. */
  onToggleAllWatchers?: (enabled: boolean) => void;
  onProposeRepair?: (feature: CrewFeatureHealth) => void;
  onViewDecision?: (feature: CrewFeatureHealth) => void;
  onDecisionButtonReady?: (featureId: string, button: HTMLButtonElement) => void;
  onRegisterFeature?: (input: RegisterFeatureHealthRequest) => unknown | Promise<unknown>;
  onMaintenanceChanged?: () => void;
  disabled?: boolean;
}

const HEALTH_BADGES: Record<FeatureHealthState, { label: string; className: string }> = {
  verified: { label: "Verified", className: "cng-tag" },
  at_risk: { label: "At risk", className: "cng-tag cng-tag-amber" },
  invalidated: { label: "Invalidated", className: "cng-tag cng-tag-red" },
  restored: { label: "Restored", className: "cng-tag" },
};

function splitList(value: FormDataEntryValue | null): string[] {
  return String(value ?? "")
    .split(/[\n,]/)
    .map((item) => item.trim())
    .filter(Boolean);
}

/** Pass 614 (`crew-feature-health`): Continuous Feature Maintenance with explicit text badges
 *  and reversible watcher pause that preserves all bound decisions and evidence. */
export function FeatureHealthCard({
  state,
  onToggleWatcher,
  onToggleAllWatchers,
  onProposeRepair,
  onViewDecision,
  onDecisionButtonReady,
  onRegisterFeature,
  onMaintenanceChanged,
  disabled = false,
}: FeatureHealthCardProps): JSX.Element {
  const hasAutonomousData = Boolean(state.policy || (state.jobs && state.jobs.length > 0));
  const [policyExpanded, setPolicyExpanded] = useState<boolean | null>(null);
  const showMaintenance = policyExpanded ?? hasAutonomousData;
  const pausedFeatures = state.features.filter((feature) => !feature.watcherEnabled);
  const allPaused = state.features.length > 0 && pausedFeatures.length === state.features.length;
  const pauseAllRef = useRef<HTMLInputElement>(null);
  const pendingPauseAllFocus = useRef(false);
  const submittingRef = useRef(false);
  const pauseAllDisabled = disabled || (!onToggleWatcher && !onToggleAllWatchers);
  const totalDecisions = state.features.reduce((sum, feature) => sum + feature.boundDecisionIds.length, 0);
  const totalChecks = state.features.reduce((sum, feature) => sum + feature.boundCheckIds.length, 0);

  useEffect(() => {
    pendingPauseAllFocus.current = false;
    setPolicyExpanded(null);
  }, [state.projectId]);

  useEffect(() => {
    if (pauseAllDisabled || !pendingPauseAllFocus.current) return;
    pendingPauseAllFocus.current = false;
    const active = document.activeElement;
    if (active === null || active === document.body || active === document.documentElement) {
      pauseAllRef.current?.focus({ preventScroll: true });
    }
  }, [pauseAllDisabled, allPaused]);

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

  const register = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!onRegisterFeature || disabled || submittingRef.current) return;
    const formEl = event.currentTarget;
    const form = new FormData(formEl);
    submittingRef.current = true;
    let result: unknown;
    try {
      result = onRegisterFeature({
        featureKey: String(form.get("featureKey") ?? "").trim(),
        title: String(form.get("title") ?? "").trim(),
        boundDecisionIds: splitList(form.get("boundDecisionIds")),
        boundCheckIds: splitList(form.get("boundCheckIds")),
        boundPaths: splitList(form.get("boundPaths")),
        boundDesignFrames: splitList(form.get("boundDesignFrames")),
      });
    } catch {
      submittingRef.current = false;
      return;
    }
    void Promise.resolve(result).then((ok) => {
      if (ok !== false && formEl.isConnected) formEl.reset();
    }, () => undefined).finally(() => {
      submittingRef.current = false;
    });
  };

  return (
    <section className="cng-section" aria-label="Continuous Feature Maintenance">
      <div className="cng-card cng-card-surface">
        <div className="cng-line">
          <h3 className="cng-title">Continuous Feature Maintenance</h3>
          <div className="cng-row">
            <button
              type="button"
              className="cng-btn"
              aria-expanded={showMaintenance}
              onClick={() => setPolicyExpanded((value) => !(value ?? hasAutonomousData))}
            >
              Autonomous maintenance
            </button>
            {state.features.length > 0 ? (
              <label className="cng-toggle-row">
                <input
                  ref={pauseAllRef}
                  type="checkbox"
                  checked={allPaused}
                  disabled={pauseAllDisabled}
                  onChange={(event) => {
                    pendingPauseAllFocus.current = document.activeElement === event.currentTarget;
                    toggleAll(event.target.checked);
                  }}
                />
                Pause watcher
              </label>
            ) : null}
          </div>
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
                        aria-label={`${feature.watcherEnabled ? "Pause watcher" : "Resume watcher"}: ${feature.title}`}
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
                        aria-label={`Propose bounded repair: ${feature.title}`}
                        disabled={disabled}
                        onClick={() => onProposeRepair(feature)}
                      >
                        Propose bounded repair
                      </button>
                    ) : null}
                    {feature.boundDecisionIds.length > 0 && onViewDecision ? (
                      <button
                        ref={(button) => { if (button) onDecisionButtonReady?.(feature.id, button); }}
                        type="button"
                        className="cng-btn cng-btn-quiet"
                        aria-label={`View bound decision: ${feature.title}`}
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

        {onRegisterFeature ? (
          <details className="cng-disclosure">
            <summary className="cng-disclosure-summary">Register feature</summary>
            <form className="cng-form" aria-label="Register feature watcher" onSubmit={register}>
              <label className="cng-field">
                Feature key
                <input className="cng-input" name="featureKey" required />
              </label>
              <label className="cng-field">
                Title
                <input className="cng-input" name="title" required />
              </label>
              <label className="cng-field">
                Bound paths
                <input className="cng-input" name="boundPaths" placeholder="src/theme.ts, export/csv.ts" />
              </label>
              <label className="cng-field">
                Bound design frames
                <input className="cng-input" name="boundDesignFrames" placeholder="crew-activity" />
              </label>
              <label className="cng-field">
                Bound check IDs
                <input className="cng-input" name="boundCheckIds" placeholder="check-id" />
              </label>
              <label className="cng-field">
                Bound decision IDs
                <input className="cng-input" name="boundDecisionIds" placeholder="decision-id" />
              </label>
              <div className="cng-actions">
                <button type="submit" className="cng-btn cng-btn-primary" disabled={disabled}>
                  Register watcher
                </button>
              </div>
            </form>
          </details>
        ) : null}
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

      {showMaintenance ? (
        <AutonomousMaintenancePanel
          key={state.projectId}
          projectId={state.projectId}
          initialPolicy={state.policy}
          initialJobs={state.jobs}
          disabled={disabled}
          onPolicyUpdated={() => onMaintenanceChanged?.()}
        />
      ) : null}
    </section>
  );
}
