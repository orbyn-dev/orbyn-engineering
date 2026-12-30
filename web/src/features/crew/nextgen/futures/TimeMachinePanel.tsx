import { useEffect, useId, useRef, useState, type FormEvent, type JSX } from "react";
import type { TimeMachineCheckOutcome } from "../../../../generated/TimeMachineCheckOutcome";
import type { TimeMachineReplayResponse } from "../../../../generated/TimeMachineReplayResponse";
import type { TimeMachineVerifyProfile } from "../../../../generated/TimeMachineVerifyProfile";
import { runTimeMachineReplay } from "../api/engineeringFuturesApi";
import "./engineeringFutures.css";

const OUTCOME_PILL: Record<TimeMachineCheckOutcome, { label: string; cls: string }> = {
  passed: { label: "Passed", cls: "ef-pill ef-pill-good" },
  failed: { label: "Failed", cls: "ef-pill ef-pill-bad" },
  notRun: { label: "Not run", cls: "ef-pill ef-pill-warn" },
  timedOut: { label: "Timed out", cls: "ef-pill ef-pill-bad" },
  unsupported: { label: "Unsupported", cls: "ef-pill ef-pill-warn" },
};

export interface TimeMachinePanelProps { projectId: string; initialResponse?: TimeMachineReplayResponse | null; disabled?: boolean; }

export function TimeMachinePanel({ projectId, initialResponse = null, disabled = false }: TimeMachinePanelProps): JSX.Element {
  const headingId = useId();
  const [targetCommit, setTargetCommit] = useState("");
  const [tipRef, setTipRef] = useState("HEAD");
  const [maxCommits, setMaxCommits] = useState("16");
  const [verifyProfile, setVerifyProfile] = useState<TimeMachineVerifyProfile>("none");
  const [response, setResponse] = useState<TimeMachineReplayResponse | null>(initialResponse);
  const [running, setRunning] = useState(false);
  const [cancelled, setCancelled] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const requestRef = useRef<AbortController | null>(null);

  useEffect(() => {
    setResponse(initialResponse); setRunning(false); setCancelled(false); setError(null);
    return () => { requestRef.current?.abort(); };
  }, [projectId, initialResponse]);

  const executeReplay = async (event?: FormEvent) => {
    event?.preventDefault();
    const target = targetCommit.trim();
    if (!target) return;
    requestRef.current?.abort();
    const controller = new AbortController();
    requestRef.current = controller;
    setRunning(true); setCancelled(false); setError(null);
    try {
      const next = await runTimeMachineReplay(projectId, {
        targetCommit: target, ...(tipRef.trim() ? { tipRef: tipRef.trim() } : {}),
        maxCommits: Math.max(1, Number(maxCommits) || 16), verifyProfile,
      }, controller.signal);
      if (!controller.signal.aborted) setResponse(next);
    } catch (err) {
      if (!controller.signal.aborted) setError(err instanceof Error ? err.message : "Could not load replay results.");
    } finally { if (!controller.signal.aborted) setRunning(false); }
  };

  const cancelReplay = () => { requestRef.current?.abort(); setRunning(false); setCancelled(true); };
  const incompatible = response?.firstIncompatibleCommit ?? null;

  return (
    <section className="ef-panel" aria-labelledby={headingId} aria-busy={running || undefined}>
      <div className="cng-line">
        <h4 id={headingId} className="cng-title">Engineering time machine</h4>
        <span className="ef-pill ef-pill-good">Disposable checkout · Source Git history untouched</span>
      </div>
      <form className="cng-form" aria-label="Bounded time machine replay" onSubmit={(e) => void executeReplay(e)}>
        <label className="cng-field">Target commit<input className="cng-input" value={targetCommit} placeholder="a19f02d" disabled={disabled || running} onChange={(e) => setTargetCommit(e.target.value)} required /></label>
        <label className="cng-field">Tip ref<input className="cng-input" value={tipRef} disabled={disabled || running} onChange={(e) => setTipRef(e.target.value)} /></label>
        <label className="cng-field">Max commits<input className="cng-input" type="number" min="1" max="64" value={maxCommits} disabled={disabled || running} onChange={(e) => setMaxCommits(e.target.value)} /></label>
        <label className="cng-field">Verify profile
          <select className="cng-input" value={verifyProfile} disabled={disabled || running} onChange={(e) => setVerifyProfile(e.target.value as TimeMachineVerifyProfile)}>
            <option value="none">Git replay only (none)</option>
            <option value="nodeTest">Node test (nodeTest)</option>
            <option value="cargoCheckAndTest">Cargo check &amp; test</option>
          </select>
        </label>
        <div className="cng-actions">
          <button type="submit" className="cng-btn cng-btn-primary" disabled={disabled || running || !targetCommit.trim()}>{running ? "Replaying…" : "Run bounded replay"}</button>
          {running ? <button type="button" className="cng-btn cng-btn-danger" onClick={cancelReplay}>Stop waiting</button> : null}
        </div>
      </form>
      {running ? <><div className="ef-skel" role="status" aria-label="Replaying commits" /><div className="ef-skel ef-skel-short" /></> : null}
      {error ? <div className="ef-banner ef-banner-bad" role="alert"><span>{error}</span><button type="button" className="cng-btn" disabled={disabled || !targetCommit.trim()} onClick={() => void executeReplay()}>Retry</button></div> : null}
      {cancelled ? <div className="ef-banner ef-banner-warn" role="status">Stopped waiting. The replay may still be running.</div> : null}
      {!running && !response && !error && !cancelled ? <p className="cng-muted">No regression replay active. Enter a target commit to replay capabilities in a disposable checkout.</p> : null}
      {response && !cancelled ? (
        <div className="cng-stack">
          <div className="cng-line">
            <strong className="cng-lead">Replay summary · target <span className="cng-mono">{response.targetCommit}</span></strong>
            <div className="cng-row">
              <span className={response.gitReplayOk ? "ef-pill ef-pill-good" : "ef-pill ef-pill-bad"}>Git replay: {response.gitReplayOk ? "Clean apply" : "Conflict / Halted"}</span>
              <span className={OUTCOME_PILL[response.buildStatus].cls}>Build: {OUTCOME_PILL[response.buildStatus].label}</span>
              <span className={OUTCOME_PILL[response.testStatus].cls}>Tests: {OUTCOME_PILL[response.testStatus].label}</span>
              <span className={response.behaviorallyVerified ? "ef-pill ef-pill-good" : "ef-pill ef-pill-warn"}>
                {response.behaviorallyVerified ? "Behaviorally verified" : "Not behaviorally verified (Git replay only)"}
              </span>
            </div>
          </div>
          {response.unresolvedDependencies.length > 0 ? (
            <div className="ef-banner ef-banner-warn" role="status">
              <strong>Unresolved dependencies</strong>
              <span className="cng-mono">{response.unresolvedDependencies.join(", ")}</span>
            </div>
          ) : null}
          <ol className="ef-commits" aria-label="Bounded commit replay">
            {response.steps.length > 0 ? response.steps.map((step) => (
              <li key={`${step.commitId}-${step.capabilityId}`} className={step.gitReplayOk ? "ef-commit" : "ef-commit ef-commit-conflict"}>
                <strong>{step.commitId} · {step.capabilityId}</strong>
                <span className={step.gitReplayOk ? "ef-pill ef-pill-good" : "ef-pill ef-pill-bad"}>Git replay: {step.gitReplayOk ? "Clean apply" : step.status}</span>
                <span className={OUTCOME_PILL[step.buildStatus].cls}>Build: {OUTCOME_PILL[step.buildStatus].label}</span>
                <span className={OUTCOME_PILL[step.testStatus].cls}>Tests: {OUTCOME_PILL[step.testStatus].label}</span>
                <span className={step.behaviorallyVerified ? "ef-pill ef-pill-good" : "ef-pill ef-pill-warn"}>{step.behaviorallyVerified ? "Behaviorally verified" : "Not behaviorally verified"}</span>
              </li>
            )) : (
              <>
                {(response.gitReplayedCapabilities.length > 0 ? response.gitReplayedCapabilities : response.survivingCapabilities).map((cap) => (
                  <li key={cap} className="ef-commit">
                    <strong>{cap}</strong>
                    <span className="ef-pill ef-pill-good">Git replay: Clean apply</span>
                    <span className="ef-pill ef-pill-warn">{response.behaviorallyVerified ? "Behaviorally verified" : "Not behaviorally verified (Git replay only)"}</span>
                  </li>
                ))}
                {incompatible ? (
                  <li className="ef-commit ef-commit-conflict">
                    <strong>{incompatible.commitId} · {incompatible.capabilityId}</strong>
                    <span className="ef-pill ef-pill-bad">Git replay: Conflict</span>
                    <span className="ef-pill ef-pill-warn">Build/test verification: Not run</span>
                    <small>firstIncompatibleCommit</small>
                  </li>
                ) : null}
              </>
            )}
          </ol>
          {response.gitReplayedCapabilities.length > 0 || response.preservedIndependentFeatures.length > 0 ? (
            <div className="ef-banner">
              <span>Git replayed: <strong>{response.gitReplayedCapabilities.join(", ") || "none"}</strong> · Preserved independent features: <strong>{response.preservedIndependentFeatures.join(", ") || "none"}</strong></span>
            </div>
          ) : null}
          {incompatible ? (
            <div className="ef-panel ef-panel-red" role="region" aria-label="First incompatible commit">
              <div className="cng-line"><strong className="cng-lead">Halted at firstIncompatibleCommit · <span className="cng-mono">{incompatible.commitId}</span></strong><span className="ef-pill ef-pill-bad">{incompatible.capabilityId}</span></div>
              <p className="cng-muted">Conflicting paths: <span className="cng-mono">{incompatible.conflictingPaths.join(", ") || "none"}</span>{incompatible.missingSymbols.length > 0 ? <> · Missing symbols: <span className="cng-mono">{incompatible.missingSymbols.join(", ")}</span></> : null}</p>
              {response.dependencyTrace.length > 0 ? (
                <ul className="cng-list" aria-label="Dependency trace">
                  {response.dependencyTrace.map((edge, idx) => (
                    <li key={`${edge.fromCommit}-${edge.toCommit}-${idx}`} className="cng-item">
                      <span><span className="cng-mono">{edge.fromCommit}</span> → <span className="cng-mono">{edge.toCommit}</span> · {edge.reason}</span>
                      <span className="cng-mono">{edge.sharedPaths.join(", ")}</span>
                    </li>
                  ))}
                </ul>
              ) : null}
              {response.conflictFiles.length > 0 ? (
                <pre className="ef-diff" tabIndex={0} aria-label="Redacted conflict files">
                  {response.conflictFiles.map((file) => <span key={file} className="ef-diff-del">CONFLICT (read-only · secrets redacted): {file}</span>)}
                </pre>
              ) : null}
            </div>
          ) : null}
          <div className="ef-panes">
            <div className="ef-pane">
              <strong className="cng-lead">Direct git revert</strong>
              <p className="cng-muted">{response.directRevertComparison.clean ? "Clean revert" : `Conflicts: ${response.directRevertComparison.conflictFiles.join(", ") || "yes"}`}</p>
              <p className="cng-muted">Lost capabilities: {response.directRevertComparison.lostCapabilities.join(", ") || "none"}</p>
            </div>
            <div className="ef-pane">
              <strong className="cng-lead">Time machine replay</strong>
              <p className="cng-body">Preserved over direct revert: {response.directRevertComparison.preservedOverDirectRevert.join(", ") || "none"}</p>
              <p className="cng-muted">{response.sourceRepoUntouched ? "Source Git repository untouched." : "Disposable checkout isolated."}</p>
            </div>
          </div>
        </div>
      ) : null}
    </section>
  );
}
