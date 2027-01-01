import { useCallback, useEffect, useId, useRef, useState, type FormEvent, type JSX, type KeyboardEvent } from "react";
import type { ImmunityEvaluationReport } from "../../../../generated/ImmunityEvaluationReport";
import type { ImmunityProjectView } from "../../../../generated/ImmunityProjectView";
import type { ImmunityRuleDecisionAction } from "../../../../generated/ImmunityRuleDecisionAction";
import type { ImmunityRuleRecord } from "../../../../generated/ImmunityRuleRecord";
import type { ImmunityRuleState } from "../../../../generated/ImmunityRuleState";
import { decideImmunityRule, evaluateBugImmunity, getBugImmunity } from "../api/engineeringFuturesApi";
import "./engineeringFutures.css";

type TabFilter = "all" | ImmunityRuleState;
const TABS: Array<{ id: TabFilter; label: string }> = [
  { id: "all", label: "All" }, { id: "proposed", label: "Proposed" }, { id: "active", label: "Active" },
  { id: "rejected", label: "Rejected" }, { id: "retired", label: "Retired" },
];
const STATE_PILL: Record<ImmunityRuleState, string> = {
  proposed: "ef-pill ef-pill-warn", active: "ef-pill ef-pill-good", rejected: "ef-pill ef-pill-bad", retired: "ef-pill",
};

export interface BugImmunityPanelProps {
  projectId: string; initialView?: ImmunityProjectView; staleEvidence?: boolean; pausedUncertainEffect?: boolean; disabled?: boolean;
}

export function BugImmunityPanel({ projectId, initialView, staleEvidence = false, pausedUncertainEffect = false, disabled = false }: BugImmunityPanelProps): JSX.Element {
  const headingId = useId();
  const [view, setView] = useState<ImmunityProjectView | null>(initialView ?? null);
  const [loading, setLoading] = useState(!initialView);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [statusMsg, setStatusMsg] = useState<string | null>(null);
  const [tab, setTab] = useState<TabFilter>("all");
  const [selectedId, setSelectedId] = useState<string | null>(initialView?.rules[0]?.id ?? null);
  const [componentId, setComponentId] = useState("billing_handoff");
  const [ownerTokenKind, setOwnerTokenKind] = useState("epoch");
  const [provisionalEval, setProvisionalEval] = useState(true);
  const [decisionNotes, setDecisionNotes] = useState<Record<string, string>>({});
  const [fetchKey, setFetchKey] = useState(initialView ? 0 : 1);
  const actionTokenRef = useRef(0);
  const tabRef = useRef(tab);
  tabRef.current = tab;
  const selectedIdRef = useRef(selectedId);
  selectedIdRef.current = selectedId;
  const tabRefs = useRef<Partial<Record<TabFilter, HTMLButtonElement | null>>>({});
  const reload = useCallback(() => setFetchKey((k) => k + 1), []);

  useEffect(() => {
    actionTokenRef.current += 1;
    setBusy(false); setError(null); setStatusMsg(null); setDecisionNotes({});
    return () => { actionTokenRef.current += 1; };
  }, [projectId]);

  useEffect(() => {
    if (!initialView) return;
    setView(initialView);
    const visible = tabRef.current === "all" ? initialView.rules : initialView.rules.filter((r) => r.state === tabRef.current);
    setSelectedId((cur) => (cur && visible.some((r) => r.id === cur) ? cur : visible[0]?.id ?? null));
    setLoading(false); setError(null); setFetchKey(0);
  }, [initialView]);

  useEffect(() => {
    if (fetchKey === 0) return;
    const controller = new AbortController();
    setLoading(true); setError(null);
    void getBugImmunity(projectId, controller.signal).then((data) => {
      if (controller.signal.aborted) return;
      setView(data);
      const visible = tabRef.current === "all" ? data.rules : data.rules.filter((r) => r.state === tabRef.current);
      setSelectedId((cur) => (cur && visible.some((r) => r.id === cur) ? cur : visible[0]?.id ?? null));
      setLoading(false);
    }).catch((err) => {
      if (!controller.signal.aborted) { setError(err instanceof Error ? err.message : "Runner unavailable — no transfer verdict recorded."); setLoading(false); }
    });
    return () => controller.abort();
  }, [projectId, fetchKey]);

  const rules = view?.rules ?? [], runs = view?.runs ?? [];
  const filtered = tab === "all" ? rules : rules.filter((r) => r.state === tab);
  const provisionalRules = filtered.filter((r) => r.state === "proposed");
  const decidedRules = filtered.filter((r) => r.state !== "proposed");
  const selectedRule: ImmunityRuleRecord | null = selectedId ? (filtered.find((r) => r.id === selectedId) ?? null) : null;
  const latestRun: ImmunityEvaluationReport | null = selectedRule ? (runs.find((run) => run.ruleId === selectedRule.id) ?? null) : null;
  const decisionReason = selectedRule ? (decisionNotes[selectedRule.id] ?? "") : "";

  const selectRule = (ruleId: string) => {
    if (ruleId !== selectedId) { setError(null); setStatusMsg(null); }
    setSelectedId(ruleId);
  };

  const selectTab = (nextTab: TabFilter) => {
    setTab(nextTab);
    const nextFiltered = nextTab === "all" ? rules : rules.filter((r) => r.state === nextTab);
    if (selectedId && !nextFiltered.some((r) => r.id === selectedId)) {
      setSelectedId(null);
      setError(null);
      setStatusMsg(null);
    }
  };

  const onTabKey = (index: number, event: KeyboardEvent<HTMLButtonElement>) => {
    const next = event.key === "ArrowRight" ? (index + 1) % TABS.length
      : event.key === "ArrowLeft" ? (index - 1 + TABS.length) % TABS.length
      : event.key === "Home" ? 0 : event.key === "End" ? TABS.length - 1 : -1;
    if (next < 0) return;
    event.preventDefault();
    const target = TABS[next];
    if (target) {
      selectTab(target.id);
      tabRefs.current[target.id]?.focus();
    }
  };

  const runMutation = async (op: (isCurrent: () => boolean) => Promise<void>, errMsg: string) => {
    const token = ++actionTokenRef.current;
    const isCurrent = () => actionTokenRef.current === token;
    setBusy(true); setError(null); setStatusMsg(null);
    try { await op(isCurrent); } catch (err) {
      if (isCurrent()) setError(err instanceof Error ? err.message : errMsg);
    } finally { if (isCurrent()) setBusy(false); }
  };

  const handleDecide = (rule: ImmunityRuleRecord, action: ImmunityRuleDecisionAction) => {
    const reason = (decisionNotes[rule.id] ?? "").trim();
    void runMutation(async (isCurrent) => {
      const updated = await decideImmunityRule(projectId, rule.id, { action, digest: rule.digest, ...(reason ? { reason } : {}) });
      if (!isCurrent()) return;
      setView((cur) => cur ? { ...cur, rules: cur.rules.map((r) => (r.id === updated.id ? updated : r)) } : cur);
      setDecisionNotes((prev) => {
        if (!(rule.id in prev)) return prev;
        const next = { ...prev };
        delete next[rule.id];
        return next;
      });
      if (tabRef.current !== "all" && updated.state !== tabRef.current) {
        const shouldRestoreFocus = selectedIdRef.current === updated.id;
        setSelectedId((cur) => (cur === updated.id ? null : cur));
        if (shouldRestoreFocus) tabRefs.current[tabRef.current]?.focus();
      }
      setStatusMsg(`Rule ${updated.title} marked ${updated.state}.`);
    }, "Could not record rule decision.");
  };

  const handleEvaluate = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!selectedRule || !componentId.trim()) return;
    void runMutation(async (isCurrent) => {
      const report = await evaluateBugImmunity(projectId, {
        ruleId: selectedRule.id, provisional: provisionalEval,
        target: { componentId: componentId.trim(), ownerTokenKind: ownerTokenKind.trim() || "epoch", startOp: "start", transferOp: "transfer", completeOp: "complete", stateProbeOp: "probe" },
      });
      if (!isCurrent()) return;
      setView((cur) => cur ? { ...cur, runs: [report, ...cur.runs] } : cur);
      setStatusMsg(report.cancelled ? "Evaluation cancelled — incomplete run is not a pass." : `Evaluated ${report.componentId}: ${report.verdict}${report.provisional ? " (provisional)" : ""}.`);
    }, "Runner unavailable — no transfer verdict recorded.");
  };

  const locked = disabled || busy;
  const acceptBlocked = locked || staleEvidence || pausedUncertainEffect || Boolean(latestRun?.cancelled) || (latestRun !== null && !latestRun.negativeControlPassed);
  const verdictCls = latestRun?.cancelled ? "ef-pill ef-pill-warn"
    : latestRun?.verdict === "fixVerifiedWithControls" ? "ef-pill ef-pill-good"
    : latestRun?.verdict === "falseAlarmDetected" || latestRun?.verdict === "failureReproducedTwice" ? "ef-pill ef-pill-bad" : "ef-pill";

  return (
    <section className="ef-panel" aria-labelledby={headingId} aria-busy={loading || busy || undefined}>
      <div className="cng-line">
        <h3 id={headingId} className="cng-title">Bug immunity rules</h3>
        <div className="cng-row"><span className="ef-pill ef-pill-blue">{rules.length} rules</span><span className="ef-pill ef-pill-warn">{runs.filter((r) => r.provisional).length} provisional runs</span></div>
      </div>
      {loading ? <><div className="ef-skel" role="status" aria-label="Loading bug immunity" /><div className="ef-skel ef-skel-short" /></> : null}
      {error ? <div className="ef-banner ef-banner-bad" role="alert"><span>{error}</span><button type="button" className="cng-btn" onClick={reload}>Retry</button></div> : null}
      {pausedUncertainEffect ? <div className="ef-banner ef-banner-warn" role="status"><strong>PausedUncertainEffect</strong><span>Restart interrupted provisional replay; Accept rule disabled.</span></div> : null}
      {staleEvidence ? <div className="ef-banner ef-banner-warn" role="status"><strong>Stale evidence</strong><span>Target fixture changed; Accept rule disabled until re-evaluated.</span></div> : null}
      {statusMsg ? <p className="cng-muted" role="status">{statusMsg}</p> : null}
      <div className="ef-tabs" role="tablist" aria-label="Filter immunity rules">
        {TABS.map((item, idx) => {
          const count = item.id === "all" ? rules.length : rules.filter((r) => r.state === item.id).length;
          return <button key={item.id} ref={(el) => { tabRefs.current[item.id] = el; }} type="button" role="tab" className="ef-tab" aria-selected={tab === item.id} tabIndex={tab === item.id ? 0 : -1} onClick={() => selectTab(item.id)} onKeyDown={(e) => onTabKey(idx, e)}>{item.label} ({count})</button>;
        })}
      </div>
      {!loading && rules.length === 0 ? <p className="cng-muted">No immunity rules proposed yet.</p> : (
        <div className="cng-stack">
          <strong className="cng-lead">Provisional executions (automatic · non-binding)</strong>
          {provisionalRules.length === 0 ? <p className="cng-muted">No provisional rules in this filter.</p> : (
            <ul className="cng-list" aria-label="Provisional immunity rules">
              {provisionalRules.map((rule) => (
                <li key={rule.id} className="cng-item">
                  <div><strong>{rule.title} · {rule.sourceComponent}</strong><p className="cng-muted">rev <span className="cng-mono">{rule.sourceRevision}</span> · Person approval required</p></div>
                  <div className="cng-row"><span className={STATE_PILL[rule.state]}>{rule.state}</span><button type="button" className="cng-btn" onClick={() => selectRule(rule.id)}>Inspect diff</button></div>
                </li>
              ))}
            </ul>
          )}
          <strong className="cng-lead">Accepted &amp; historical immunity rules</strong>
          {decidedRules.length === 0 ? <p className="cng-muted">No accepted, rejected, or retired rules in this filter.</p> : (
            <ul className="cng-list" aria-label="Decided immunity rules">
              {decidedRules.map((rule) => (
                <li key={rule.id} className="cng-item">
                  <div><strong>{rule.title} · {rule.sourceComponent}</strong><p className="cng-muted">{rule.effectiveness.truePositives} true catches · {rule.effectiveness.falsePositives} false positives</p></div>
                  <div className="cng-row"><span className={STATE_PILL[rule.state]}>{rule.state}</span><button type="button" className="cng-btn" onClick={() => selectRule(rule.id)}>Inspect diff</button></div>
                </li>
              ))}
            </ul>
          )}
        </div>
      )}
      {selectedRule ? (
        <div className="cng-card cng-card-surface" role="region" aria-label={`Transfer evidence for ${selectedRule.title}`}>
          <div className="cng-line"><strong className="cng-lead">Transfer evidence · {selectedRule.title}</strong><span className={STATE_PILL[selectedRule.state]}>{selectedRule.state}</span></div>
          <div className="ef-panes">
            <div className="ef-pane">
              <div className="cng-line"><strong>Source fix</strong><span className="cng-mono">{selectedRule.sourceRevision}</span></div>
              <p className="cng-muted">Pattern: {selectedRule.pattern} · Component: <span className="cng-mono">{selectedRule.sourceComponent}</span></p>
              <p className="cng-muted">Digest lock: <span className="cng-mono">{selectedRule.digest}</span></p>
            </div>
            <div className="ef-pane">
              <div className="cng-line"><strong>Analogous target verification</strong><span className={verdictCls}>{latestRun ? (latestRun.cancelled ? "Cancelled — not a pass" : latestRun.verdict) : "Not run yet"}</span></div>
              {latestRun?.minimizedSteps?.length ? (
                <ol className="ef-trace">
                  {latestRun.minimizedSteps.map((step, i) => (
                    <li key={`${step.op}-${i}`} className={step.kind === "transferOwnership" ? "ef-trace-del" : step.kind === "probe" ? "ef-trace-add" : undefined}>{step.op} ({step.kind} · owner {step.owner} · {step.holdMs}ms)</li>
                  ))}
                </ol>
              ) : <p className="cng-muted">Run an evaluation below to verify transfer steps and controls.</p>}
            </div>
          </div>
          <div className="ef-banner"><span><span className="ef-pill">Person-only</span> Decision requires digest <span className="cng-mono">{selectedRule.digest}</span>; provisional runs never auto-repair.</span></div>
          <label className="cng-field">Decision note (optional)<input key={selectedRule.id} className="cng-input" value={decisionReason} disabled={locked} placeholder="Reason for accept/reject/retire" onChange={(e) => setDecisionNotes((prev) => ({ ...prev, [selectedRule.id]: e.target.value }))} /></label>
          <div className="cng-actions">
            <button type="button" className="cng-btn cng-btn-primary" disabled={acceptBlocked} onClick={() => handleDecide(selectedRule, "accept")}>Accept rule</button>
            <button type="button" className="cng-btn cng-btn-danger" disabled={locked} onClick={() => handleDecide(selectedRule, "reject")}>Reject</button>
            <button type="button" className="cng-btn" disabled={locked} onClick={() => handleDecide(selectedRule, "retire")}>Retire</button>
          </div>
          <form className="cng-form" aria-label="Evaluate target capability" onSubmit={handleEvaluate}>
            <label className="cng-field">Target component<input className="cng-input" value={componentId} disabled={locked} onChange={(e) => setComponentId(e.target.value)} required /></label>
            <label className="cng-field">Owner token kind<input className="cng-input" value={ownerTokenKind} disabled={locked} onChange={(e) => setOwnerTokenKind(e.target.value)} required /></label>
            <label className="cng-toggle-row cng-field-wide"><input type="checkbox" checked={provisionalEval} disabled={locked} onChange={(e) => setProvisionalEval(e.target.checked)} />Run as provisional execution (non-binding)</label>
            <div className="cng-actions"><button type="submit" className="cng-btn" disabled={locked || !componentId.trim()}>Evaluate target</button></div>
          </form>
        </div>
      ) : null}
      {rules.length > 0 ? (
        <div className="ef-table-scroll">
          <table className="cng-table" aria-label="Immunity effectiveness ledger">
            <thead><tr><th scope="col">Rule</th><th scope="col">Status</th><th scope="col">True catches</th><th scope="col">False positives</th><th scope="col">FP rate</th></tr></thead>
            <tbody>
              {rules.map((r) => (
                <tr key={r.id}>
                  <th scope="row">{r.title}</th><td><span className={STATE_PILL[r.state]}>{r.state}</span></td><td>{r.effectiveness.truePositives}</td>
                  <td className={r.effectiveness.falsePositives > 0 ? "ef-cell-fail" : undefined}>{r.effectiveness.falsePositives}{r.effectiveness.recommendRetire ? " (Recommend retire)" : r.effectiveness.needsReview ? " (Needs review)" : ""}</td>
                  <td className="cng-mono">{r.effectiveness.falsePositiveRatePermille}‰</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      ) : null}
    </section>
  );
}
