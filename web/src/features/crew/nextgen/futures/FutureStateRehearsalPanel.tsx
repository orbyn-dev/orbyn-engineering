import { useEffect, useId, useRef, useState, type FormEvent, type JSX } from "react";
import type { FutureStateFaultMode } from "../../../../generated/FutureStateFaultMode";
import type { FutureStateOperation } from "../../../../generated/FutureStateOperation";
import type { FutureStateRehearsalResponse } from "../../../../generated/FutureStateRehearsalResponse";
import type { FutureStateScenarioKind } from "../../../../generated/FutureStateScenarioKind";
import { runFutureStateRehearsal } from "../api/engineeringFuturesApi";
import "./engineeringFutures.css";

function formatOperation(op: FutureStateOperation): string {
  switch (op.op) {
    case "seedProfile": return `Seed v${op.version.version} (${op.choice})`;
    case "upgrade": return `Upgrade to v${op.toVersion.version}`;
    case "saveChoice": return `Save "${op.choice}" (gen ${op.generation})`;
    case "interruptWrite": return `Interrupt write (${op.pendingChoice})`;
    case "delayedRead": return `Delayed read @ ${op.readAtMs}ms (${op.staleChoice})`;
    case "concurrentWrite": return `Concurrent write (${op.choiceA} vs ${op.choiceB})`;
    case "offlineEdit": return `Offline edit (${op.choice})`;
    case "reconnect": return "Reconnect";
    case "accumulateHistory": return `Accumulate history (${op.entries})`;
    case "advanceClock": return `Advance clock +${op.deltaMs}ms`;
    case "reopen": return `Reopen as v${op.asVersion.version}`;
  }
}

export interface FutureStateRehearsalPanelProps {
  projectId: string; currentHeadRevision?: string; initialResult?: FutureStateRehearsalResponse | null; disabled?: boolean;
}

export function FutureStateRehearsalPanel({ projectId, currentHeadRevision, initialResult = null, disabled = false }: FutureStateRehearsalPanelProps): JSX.Element {
  const headingId = useId();
  const [scenarioKind, setScenarioKind] = useState<FutureStateScenarioKind>("realSchemaUpgradeCrash");
  const [faultMode, setFaultMode] = useState<FutureStateFaultMode>("clean");
  const [sourceRevision, setSourceRevision] = useState("");
  const [targetRevision, setTargetRevision] = useState(currentHeadRevision ?? "");
  const [result, setResult] = useState<FutureStateRehearsalResponse | null>(initialResult);
  const [selectedStep, setSelectedStep] = useState<number>(initialResult?.firstDivergentWrite?.stepIndex ?? 0);
  const [running, setRunning] = useState(false);
  const [cancelledLocally, setCancelledLocally] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const requestRef = useRef<AbortController | null>(null);

  useEffect(() => {
    setResult(initialResult); setSelectedStep(initialResult?.firstDivergentWrite?.stepIndex ?? 0);
    setRunning(false); setCancelledLocally(false); setError(null);
    return () => { requestRef.current?.abort(); };
  }, [projectId, initialResult]);

  const executeRun = async (event?: FormEvent) => {
    event?.preventDefault();
    requestRef.current?.abort();
    const controller = new AbortController();
    requestRef.current = controller;
    setRunning(true); setCancelledLocally(false); setError(null);
    try {
      const response = await runFutureStateRehearsal(projectId, {
        seed: 6030, scenarioKind, faultMode,
        ...(sourceRevision.trim() ? { sourceRevision: sourceRevision.trim() } : {}),
        ...(targetRevision.trim() ? { targetRevision: targetRevision.trim() } : {}),
      }, controller.signal);
      if (controller.signal.aborted) return;
      setResult(response); setSelectedStep(response.firstDivergentWrite?.stepIndex ?? 0);
    } catch (err) {
      if (!controller.signal.aborted) setError(err instanceof Error ? err.message : "Could not load rehearsal results.");
    } finally { if (!controller.signal.aborted) setRunning(false); }
  };

  const cancelRun = () => { requestRef.current?.abort(); setRunning(false); setCancelledLocally(true); };
  const steps = (result?.minimizedSteps ?? []).slice(0, 5);
  const isStale = Boolean(result && (!result.validForRevision || (currentHeadRevision && result.revision && currentHeadRevision !== result.revision)));
  const isCancelled = cancelledLocally || Boolean(result?.cancelled);
  const div = result?.firstDivergentWrite;
  const divOutOfWindow = Boolean(div && div.stepIndex >= steps.length);
  const activeStepOp = steps[selectedStep];
  const controlLabel = result?.cleanControlPassed ? "Clean control: Pass" : "Clean control: Failed";
  const controlCls = result?.cleanControlPassed ? "ef-pill ef-pill-good" : "ef-pill ef-pill-bad";

  return (
    <section className="ef-panel" aria-labelledby={headingId} aria-busy={running || undefined}>
      <div className="cng-line">
        <h3 id={headingId} className="cng-title">Future state upgrade rehearsal</h3>
        <span className="ef-pill ef-pill-good">Disposable SQLite store · Live profile untouched</span>
      </div>
      <form className="cng-form" aria-label="Configure future state rehearsal" onSubmit={(e) => void executeRun(e)}>
        <label className="cng-field">Scenario
          <select className="cng-input" value={scenarioKind} disabled={disabled || running} onChange={(e) => setScenarioKind(e.target.value as FutureStateScenarioKind)}>
            <option value="realSchemaUpgradeCrash">Real SQLite schema upgrade &amp; crash</option>
            <option value="longLivedAgedState">Long-lived aged SQLite state</option>
            <option value="offlineReconnect">Offline edit &amp; reconnect</option>
            <option value="profileMigration">Profile migration</option>
            <option value="synthetic">Synthetic fault replay</option>
            <option value="customOperations">Custom operations</option>
          </select>
        </label>
        <label className="cng-field">Fault mode
          <select className="cng-input" value={faultMode} disabled={disabled || running} onChange={(e) => setFaultMode(e.target.value as FutureStateFaultMode)}>
            <option value="clean">Clean control</option>
            <option value="lostUpdateOnInterrupt">Lost update on interrupt</option>
            <option value="staleReadUndoRollback">Stale read undo rollback</option>
            <option value="unsafeDowngradeOverwrite">Unsafe downgrade overwrite</option>
          </select>
        </label>
        <label className="cng-field">Source revision<input className="cng-input" value={sourceRevision} disabled={disabled || running} onChange={(e) => setSourceRevision(e.target.value)} /></label>
        <label className="cng-field">Target revision<input className="cng-input" value={targetRevision} disabled={disabled || running} onChange={(e) => setTargetRevision(e.target.value)} /></label>
        <div className="cng-actions">
          <button type="submit" className="cng-btn cng-btn-primary" disabled={disabled || running}>{running ? "Rehearsing…" : "Run rehearsal"}</button>
          {running ? <button type="button" className="cng-btn cng-btn-danger" onClick={cancelRun}>Stop waiting</button> : null}
        </div>
      </form>
      {running ? <div className="cng-card cng-card-surface" role="status"><div className="ef-skel" /><div className="ef-skel ef-skel-short" /></div> : null}
      {error ? <div className="ef-banner ef-banner-bad" role="alert"><span>{error}</span><button type="button" className="cng-btn" disabled={disabled} onClick={() => void executeRun()}>Retry</button></div> : null}
      {isCancelled ? <div className="ef-banner ef-banner-warn" role="status">{cancelledLocally ? "Stopped waiting. The rehearsal may still be running." : "Rehearsal cancelled before completion. No verdict is available."}</div> : null}
      {!running && !result && !error && !isCancelled ? <p className="cng-muted">No upgrade rehearsals for this revision yet.</p> : null}
      {result && !isCancelled ? (
        <div className="cng-stack">
          {isStale ? (
            <div className="ef-banner ef-banner-warn" role="status">
              <span><strong>Stale revision</strong> — Git HEAD moved{currentHeadRevision ? ` to ${currentHeadRevision}` : ""} since this rehearsal ({result.revision}). Rerun before recording a decision.</span>
              <span className="ef-pill ef-pill-warn">Record locked</span>
            </div>
          ) : null}
          <div className={result.binaryCompatibilityStatus === "storeFixturesOnlyUnverified" ? "ef-banner ef-banner-warn" : "ef-banner ef-banner-good"} role="status">
            <span>
              Schema <span className="cng-mono">v{result.schemaFromVersion} → v{result.schemaToVersion}</span> ·{" "}
              {result.binaryCompatibilityStatus === "storeFixturesOnlyUnverified"
                ? "Store fixtures only — desktop binaries unverified"
                : "Verified with desktop binaries"}
            </span>
            <div className="cng-row">
              <span className={result.crashRecoveryVerified ? "ef-pill ef-pill-good" : "ef-pill ef-pill-warn"}>
                Crash recovery: {result.crashRecoveryVerified ? "Verified" : "Not verified"}
              </span>
              <span className="ef-pill">Aged records: {result.agedRecordCount}</span>
              <span className={result.offlineDivergenceDetected ? "ef-pill ef-pill-bad" : "ef-pill ef-pill-good"}>
                {result.offlineDivergenceDetected ? "Offline divergence detected" : "No offline divergence"}
              </span>
            </div>
          </div>
          {result.downgradeRefusedBeforeWrite ? (
            <div className="ef-banner ef-banner-good" role="status">
              <span><strong>Fail-closed downgrade verified</strong> · Unsupported downgrade refused before mutating durable storage.</span>
              <span className="ef-pill ef-pill-good">Fail-closed verified</span>
            </div>
          ) : div?.class === "unsafeDowngrade" ? (
            <div className="ef-banner ef-banner-bad" role="alert">
              <span><strong>Unsafe write allowed</strong> · Downgrade overwrote durable state before schema check ran.</span>
              <span className="ef-pill ef-pill-bad">Downgrade not refused</span>
            </div>
          ) : null}
          {steps.length > 0 ? (
            <ol className="ef-stepper" aria-label="Upgrade rehearsal timeline">
              {steps.map((step, index) => {
                const isDiv = div?.stepIndex === index;
                return (
                  <li key={`${step.op}-${index}`}>
                    <button type="button" className={isDiv ? "ef-step ef-step-diverged" : "ef-step"}
                      aria-current={selectedStep === index ? "step" : undefined} onClick={() => setSelectedStep(index)}>
                      <strong>{index + 1}. {formatOperation(step)}</strong>
                      <span className={isDiv ? "ef-pill ef-pill-bad" : controlCls}>{isDiv ? `firstDivergentWrite · ${div.class}` : controlLabel}</span>
                    </button>
                  </li>
                );
              })}
              {div && divOutOfWindow ? (
                <li key="divergent-step">
                  <button type="button" className="ef-step ef-step-diverged" aria-current={selectedStep === div.stepIndex ? "step" : undefined} onClick={() => setSelectedStep(div.stepIndex)}>
                    <strong>{div.stepIndex + 1}. {formatOperation(div.operation)}</strong>
                    <span className="ef-pill ef-pill-bad">firstDivergentWrite · {div.class}</span>
                  </button>
                </li>
              ) : null}
            </ol>
          ) : null}
          {div ? (
            <div className="ef-banner ef-banner-bad" role="status">
              <div><strong>firstDivergentWrite at step {div.stepIndex + 1}</strong> ({div.class}) · expected <code className="cng-mono">{div.expectedDurable}</code> vs actual <code className="cng-mono">{div.actualDurable}</code></div>
              <span className={result.cleanControlPassed ? "ef-pill ef-pill-good" : "ef-pill ef-pill-warn"}>{result.cleanControlPassed ? "Clean control passed" : "Clean control failed"}</span>
            </div>
          ) : (
            <div className="ef-banner ef-banner-good" role="status"><span>No durable divergence detected · {result.cleanControlPassed ? "Clean control passed" : "Control unverified"}</span></div>
          )}
          {activeStepOp ? <p className="cng-muted" role="status">Selected step {selectedStep + 1}: <strong>{formatOperation(activeStepOp)}</strong></p> : null}
        </div>
      ) : null}
    </section>
  );
}
