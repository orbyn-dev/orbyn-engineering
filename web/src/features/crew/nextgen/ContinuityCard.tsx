import { useEffect, useId, useRef, useState, type JSX } from "react";
import { ApiFailure } from "../../../api/client";
import type { CrewContinuityState } from "../../../generated/CrewContinuityState";
import type { CrewFallbackPolicy } from "../../../generated/CrewFallbackPolicy";
import type { CrewProviderHold } from "../../../generated/CrewProviderHold";
import type { CrewWorkerCheckpoint } from "../../../generated/CrewWorkerCheckpoint";
import type { FallbackPolicyMode } from "../../../generated/FallbackPolicyMode";
import type { ProviderHoldReason } from "../../../generated/ProviderHoldReason";
import { ConfirmDialog } from "../../../ui/Dialog";
import "./nextgen.css";

export interface ContinuityCardProps {
  state: CrewContinuityState;
  bots?: string[];
  onSelectMode?: (mode: FallbackPolicyMode, policy?: CrewFallbackPolicy, botId?: string) => void;
  onResumeCheckpoint?: (checkpoint: CrewWorkerCheckpoint) => void | Promise<unknown>;
  onAbandonCheckpoint?: (checkpoint: CrewWorkerCheckpoint) => void | Promise<unknown>;
  onInspectCheckpoint?: (checkpoint: CrewWorkerCheckpoint) => void;
  onClearHold?: (hold: CrewProviderHold) => void;
  disabled?: boolean;
}

function isThenable(value: unknown): value is PromiseLike<unknown> {
  return Boolean(
    value &&
    (typeof value === "object" || typeof value === "function") &&
    "then" in value &&
    typeof (value as PromiseLike<unknown>).then === "function",
  );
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
  const sectionRef = useRef<HTMLElement>(null);
  const statusRef = useRef<HTMLParagraphElement>(null);
  const epochRef = useRef(0);
  const inFlightRef = useRef<Set<string>>(new Set());
  const settledRef = useRef<Set<string>>(new Set());
  const [inspected, setInspected] = useState<string | null>(null);
  const [pendingAbandon, setPendingAbandon] = useState<{ checkpoint: CrewWorkerCheckpoint; epoch: number } | null>(null);
  const [statusMessage, setStatusMessage] = useState<string | null>(null);
  const [inFlightCheckpoints, setInFlightCheckpoints] = useState<Record<string, "resume" | "abandon">>({});
  const [settledCheckpoints, setSettledCheckpoints] = useState<Record<string, true>>({});
  const primaryPolicy = state.policies[0];
  const [botId, setBotId] = useState(primaryPolicy?.botId ?? bots[0] ?? "");
  const selectedPolicy = state.policies.find((policy) => policy.botId === botId);
  const currentMode: FallbackPolicyMode = selectedPolicy?.mode ?? "strict";
  const hasTargets = (selectedPolicy?.orderedTargets.length ?? 0) > 0;
  const pausedCheckpoints = state.checkpoints.filter(
    (cp) => cp.status === "paused_for_owner" && !settledCheckpoints[cp.id],
  );
  const activeHolds = state.activeHolds.filter((hold) => !hold.clearedAt);
  const hasClearedHold = state.activeHolds.some((hold) => Boolean(hold.clearedAt));

  const clearInFlight = (id: string) => {
    inFlightRef.current.delete(id);
    setInFlightCheckpoints((cur) => {
      if (!(id in cur)) return cur;
      const next = { ...cur };
      delete next[id];
      return next;
    });
  };

  useEffect(() => {
    epochRef.current += 1;
    inFlightRef.current.clear();
    settledRef.current.clear();
    setInFlightCheckpoints({});
    setSettledCheckpoints({});
    setPendingAbandon(null);
    setStatusMessage(null);
    return () => { epochRef.current += 1; };
  }, [state.projectId]);

  useEffect(() => {
    const pausedIds = new Set(state.checkpoints.filter((cp) => cp.status === "paused_for_owner").map((cp) => cp.id));
    for (const id of [...settledRef.current]) if (!pausedIds.has(id)) settledRef.current.delete(id);
    setSettledCheckpoints((cur) => {
      const next: Record<string, true> = {};
      let changed = false;
      for (const id of Object.keys(cur)) {
        if (pausedIds.has(id)) next[id] = true;
        else changed = true;
      }
      return changed ? next : cur;
    });
    setPendingAbandon((cur) =>
      cur && cur.epoch === epochRef.current && pausedIds.has(cur.checkpoint.id) && !settledRef.current.has(cur.checkpoint.id) ? cur : null,
    );
  }, [state.checkpoints]);

  const handleResume = (checkpoint: CrewWorkerCheckpoint) => {
    if (disabled || !onResumeCheckpoint || inFlightRef.current.has(checkpoint.id) || settledRef.current.has(checkpoint.id)) return;
    let result: unknown;
    try { result = onResumeCheckpoint(checkpoint); } catch { return; }
    if (!isThenable(result)) return;
    const epoch = epochRef.current;
    inFlightRef.current.add(checkpoint.id);
    setInFlightCheckpoints((cur) => ({ ...cur, [checkpoint.id]: "resume" }));
    setPendingAbandon((cur) => (cur?.checkpoint.id === checkpoint.id && cur.epoch === epoch ? null : cur));
    void Promise.resolve(result).then((outcome) => {
      if (epochRef.current !== epoch) return;
      clearInFlight(checkpoint.id);
      if (outcome !== false) {
        settledRef.current.add(checkpoint.id);
        setSettledCheckpoints((cur) => ({ ...cur, [checkpoint.id]: true }));
        setPendingAbandon((cur) => (cur?.checkpoint.id === checkpoint.id && cur.epoch === epoch ? null : cur));
      }
    }, () => {
      if (epochRef.current === epoch) clearInFlight(checkpoint.id);
    });
  };

  const handleAbandonOpen = (checkpoint: CrewWorkerCheckpoint) => {
    if (disabled || !onAbandonCheckpoint || inFlightRef.current.has(checkpoint.id) || settledRef.current.has(checkpoint.id)) return;
    setPendingAbandon({ checkpoint, epoch: epochRef.current });
  };

  return (
    <section ref={sectionRef} className="cng-section" aria-label="Continuity and fallback policy">
      {statusMessage ? (
        <p ref={statusRef} className="cng-card cng-card-surface cng-body" role="status" tabIndex={-1}>
          {statusMessage}
        </p>
      ) : null}
      {pausedCheckpoints.map((checkpoint) => {
        const open = inspected === checkpoint.id;
        const checkpointBusy = disabled || Boolean(inFlightCheckpoints[checkpoint.id]);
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
                disabled={checkpointBusy || !onResumeCheckpoint}
                onClick={() => handleResume(checkpoint)}
              >
                Resume
              </button>
              <button
                type="button"
                className="cng-btn cng-btn-danger"
                aria-label={`Abandon checkpoint ${checkpoint.id}`}
                disabled={checkpointBusy || !onAbandonCheckpoint}
                onClick={() => handleAbandonOpen(checkpoint)}
              >
                Abandon
              </button>
              <button
                type="button"
                className="cng-btn"
                aria-label={`Inspect checkpoint ${checkpoint.id}`}
                disabled={checkpointBusy}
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

      {pendingAbandon && onAbandonCheckpoint ? (
        <ConfirmDialog
          key={pendingAbandon.checkpoint.id}
          title={`Abandon checkpoint “${pendingAbandon.checkpoint.id}”?`}
          confirmLabel="Abandon checkpoint"
          cancelLabel="Cancel"
          tone="danger"
          cancelFocus
          confirmDisabled={disabled || Boolean(inFlightCheckpoints[pendingAbandon.checkpoint.id]) || Boolean(settledCheckpoints[pendingAbandon.checkpoint.id])}
          fallbackFocus={() =>
            statusRef.current
            ?? sectionRef.current?.querySelector<HTMLElement>("select:not(:disabled), input:not(:disabled), button:not(:disabled)")
            ?? null
          }
          onClose={() => {
            const { checkpoint, epoch } = pendingAbandon;
            setPendingAbandon((cur) => (cur?.checkpoint.id === checkpoint.id && cur.epoch === epoch ? null : cur));
          }}
          onConfirm={async () => {
            const { checkpoint: target, epoch } = pendingAbandon;
            if (epochRef.current !== epoch || disabled || inFlightRef.current.has(target.id) || settledRef.current.has(target.id) || !pausedCheckpoints.some((cp) => cp.id === target.id)) {
              throw new ApiFailure("checkpoint_stale", "Checkpoint state is updating; cannot abandon.", 0);
            }
            inFlightRef.current.add(target.id);
            setInFlightCheckpoints((cur) => ({ ...cur, [target.id]: "abandon" }));
            try {
              const raw = onAbandonCheckpoint(target);
              const asyncCall = isThenable(raw);
              const result = await raw;
              if (epochRef.current !== epoch) return;
              if (result === false) throw new ApiFailure("checkpoint_abandon_failed", `Could not abandon checkpoint ${target.id}.`, 0);
              if (asyncCall) {
                settledRef.current.add(target.id);
                setSettledCheckpoints((cur) => ({ ...cur, [target.id]: true }));
              }
              setStatusMessage(`Abandoned checkpoint ${target.id}.`);
            } finally {
              if (epochRef.current === epoch) clearInFlight(target.id);
            }
          }}
        >
          <p className="cng-body">
            Abandoning checkpoint <span className="cng-mono">{pendingAbandon.checkpoint.id}</span> ({pendingAbandon.checkpoint.objective}) permanently stops this paused run so it can no longer be resumed.
          </p>
          {pendingAbandon.checkpoint.interruptionReason ? (
            <p className="cng-muted">Pause reason: {pendingAbandon.checkpoint.interruptionReason}</p>
          ) : null}
          <p className="cng-muted">
            Choose Cancel to keep the checkpoint paused.
          </p>
        </ConfirmDialog>
      ) : null}
    </section>
  );
}
