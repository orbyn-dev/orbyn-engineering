import { useCallback, useEffect, useId, useRef, useState, type FormEvent, type JSX } from "react";
import type { CrewRealityCandidate } from "../../../generated/CrewRealityCandidate";
import type { CrewRealityProject } from "../../../generated/CrewRealityProject";
import type { CrewRealityRun } from "../../../generated/CrewRealityRun";
import type { GateProfile } from "../../../generated/GateProfile";
import type { RealityBindingSummary } from "../../../generated/RealityBindingSummary";
import type { StartRealityRunRequest } from "../../../generated/StartRealityRunRequest";
import { crewNextGenApi } from "./api";
import { ComplexityReductionPanel } from "./futures";
import { RealityCompareCard } from "./RealityCompareCard";
import "./nextgen.css";

type Write = (action: () => Promise<unknown>) => unknown | Promise<unknown>;
const isLostFocus = (el: Element | null) =>
  el === null || el === document.body || el === document.documentElement;
const splitInputs = (form: FormData, key: string) => form.getAll(key).map((value) => String(value).trim());
const gateText = (value: boolean | undefined) => value === undefined ? "N/A" : value ? "Pass" : "Fail";

function parseGateProfileInput(raw: string): { ok: true; gateProfile?: GateProfile } | { ok: false; error: string } {
  if (!raw.trim()) return { ok: true };
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    return { ok: false, error: "Gate profile must be valid JSON." };
  }
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
    return { ok: false, error: "Gate profile must be a JSON object." };
  }
  return { ok: true, gateProfile: parsed as GateProfile };
}
const RUN_FIELDS = [
  ["Title", "title"], ["Requirement", "requirement"], ["Base revision", "baseRevision"], ["Fixture digest", "fixtureDigest"],
] as const;
const CANDIDATE_FIELDS = [
  { suffix: "Candidate 1 label", name: "candidateLabel", required: true },
  { suffix: "Candidate 1 branch", name: "candidateBranch", required: true, placeholder: "reality/candidate-a" },
  { suffix: "Candidate 1 worktree path (optional)", name: "candidatePath", required: false },
  { suffix: "Candidate 2 label", name: "candidateLabel", required: true },
  { suffix: "Candidate 2 branch", name: "candidateBranch", required: true, placeholder: "reality/candidate-b" },
  { suffix: "Candidate 2 worktree path (optional)", name: "candidatePath", required: false },
] as const;

function StartRealityForm({ projectId, write, busy }: { projectId: string; write: Write; busy: boolean }): JSX.Element {
  const [open, setOpen] = useState(false);
  const submittingRef = useRef(false);
  const api = crewNextGenApi(projectId);
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (busy || submittingRef.current) return;
    const formEl = event.currentTarget;
    const form = new FormData(formEl);
    const labels = splitInputs(form, "candidateLabel");
    const branches = splitInputs(form, "candidateBranch");
    const paths = splitInputs(form, "candidatePath");
    const candidates = labels.map((label, index) => ({
      label, worktreeBranch: branches[index] ?? "", ...(paths[index] ? { worktreePath: paths[index] } : {}),
    })).filter((candidate) => candidate.label && candidate.worktreeBranch);
    const body: StartRealityRunRequest = {
      title: String(form.get("title") ?? "").trim(), requirement: String(form.get("requirement") ?? "").trim(),
      baseRevision: String(form.get("baseRevision") ?? "").trim(), fixtureDigest: String(form.get("fixtureDigest") ?? "").trim(),
      criteria: { requireOfflineCompatible: form.get("requireOffline") === "on", requireAccessibilityPassed: form.get("requireAccessibility") === "on" },
      timeBudgetSecs: Number(form.get("timeBudgetSecs") ?? 600), spendBudgetCents: Number(form.get("spendBudgetCents") ?? 0),
      candidates,
    };
    submittingRef.current = true;
    let result: unknown;
    try {
      result = write(() => api.startRealityRun(body));
    } catch {
      submittingRef.current = false;
      return;
    }
    void Promise.resolve(result).then((ok) => {
      if (ok !== false && formEl.isConnected) {
        formEl.reset();
        setOpen(false);
      }
    }, () => undefined).finally(() => {
      submittingRef.current = false;
    });
  };
  return (
    <div className="cng-card cng-card-surface">
      <div className="cng-line">
        <strong className="cng-lead">Start a Parallel Reality run</strong>
        <button type="button" className="cng-btn" aria-expanded={open} onClick={() => setOpen((value) => !value)}>
          {open ? "Close" : "Start comparison"}
        </button>
      </div>
      {open ? (
        <form className="cng-form" aria-label="Start a Parallel Reality run" onSubmit={submit}>
          {RUN_FIELDS.map(([label, name]) => (
            <label key={name} className="cng-field">{label}<input className="cng-input" name={name} required /></label>
          ))}
          <label className="cng-field">Time budget (seconds)<input className="cng-input" name="timeBudgetSecs" type="number" min="1" defaultValue="600" required /></label>
          <label className="cng-field">Spend budget (cents)<input className="cng-input" name="spendBudgetCents" type="number" min="0" defaultValue="0" required /></label>
          {CANDIDATE_FIELDS.map((field) => (
            <label key={field.suffix} className="cng-field">{field.suffix}
              <input className="cng-input" name={field.name} required={field.required} placeholder={"placeholder" in field ? field.placeholder : undefined} />
            </label>
          ))}
          <label className="cng-toggle-row"><input type="checkbox" name="requireOffline" />Require offline compatibility</label>
          <label className="cng-toggle-row"><input type="checkbox" name="requireAccessibility" />Require accessibility</label>
          <div className="cng-actions"><button type="submit" className="cng-btn cng-btn-primary" disabled={busy}>Start run</button></div>
        </form>
      ) : null}
    </div>
  );
}

function CandidateDetail({ candidate, loading = false }: { candidate: CrewRealityCandidate; loading?: boolean }): JSX.Element {
  const metrics = Object.entries(candidate.metrics);
  return (
    <div className="cng-detail" role="region" aria-label={`Inspected candidate ${candidate.label}`} aria-busy={loading || undefined}>
      <div className="cng-line">
        <strong className="cng-lead">{candidate.label}</strong>
        <div className="cng-tags">
          {loading ? <span className="cng-tag cng-tag-muted" role="status">Refreshing details…</span> : null}
          <span className="cng-tag cng-tag-muted">{candidate.status}</span>
        </div>
      </div>
      <p className="cng-muted">Branch <span className="cng-mono">{candidate.worktreeBranch}</span>{candidate.worktreePath ? <> · worktree <span className="cng-mono">{candidate.worktreePath}</span></> : null}</p>
      <p className="cng-muted">
        functional {gateText(candidate.functionalPassed)} · existing tests {gateText(candidate.existingTestsPassed)} · migration {gateText(candidate.migrationCompatible)} · security {gateText(candidate.securityPassed)} · offline {gateText(candidate.offlineCompatible)} · accessibility {gateText(candidate.accessibilityPassed)}
      </p>
      <p className="cng-muted">
        p95 latency {candidate.latencyP95Ms !== undefined ? `${candidate.latencyP95Ms} ms` : "N/A"} · peak memory {candidate.memoryPeakMb !== undefined ? `${candidate.memoryPeakMb} MB` : "N/A"}{candidate.evidenceUri ? <> · evidence <span className="cng-mono">{candidate.evidenceUri}</span></> : null}
      </p>
      {metrics.length > 0 ? <p className="cng-muted">{metrics.map(([key, value]) => `${key}=${value}`).join(" · ")}</p> : null}
    </div>
  );
}

function RealityRunCard({ projectId, run, write, busy }: { projectId: string; run: CrewRealityRun; write: Write; busy: boolean }): JSX.Element {
  const api = crewNextGenApi(projectId);
  const gateProfileId = useId();
  const gateProfileHintId = `${gateProfileId}-hint`;
  const gateProfileErrorId = `${gateProfileId}-error`;
  const [inspectedId, setInspectedId] = useState<string | null>(null);
  const [inspectingId, setInspectingId] = useState<string | null>(null);
  const [inspectedOverride, setInspectedOverride] = useState<{ base: CrewRealityRun; run: CrewRealityRun } | null>(null);
  const [binding, setBinding] = useState<RealityBindingSummary | null>(null);
  const [bindComparisonId, setBindComparisonId] = useState("");
  const [mapping, setMapping] = useState<Record<string, string>>({});
  const [importComparisonId, setImportComparisonId] = useState("");
  const [gateProfileText, setGateProfileText] = useState("");
  const [gateError, setGateError] = useState<string | null>(null);
  const [bindFocusSeq, setBindFocusSeq] = useState(0);
  const outcomeHeadingRef = useRef<HTMLHeadingElement>(null);
  const inspectButtonRefs = useRef(new Map<string, HTMLButtonElement>());
  const inspectFocusCandidateRef = useRef<string | null>(null);
  const inspectingRef = useRef(false);
  const bindFormRef = useRef<HTMLFormElement>(null);
  const bindButtonRef = useRef<HTMLButtonElement>(null);
  const bindingStatusRef = useRef<HTMLParagraphElement>(null);
  const bindSubmittingRef = useRef(false);
  const bindManageFocusRef = useRef(false);
  const bindSubmitOriginRef = useRef<Element | null>(null);
  const bindFocusKindRef = useRef<"success" | "error" | null>(null);
  const current = inspectedOverride && inspectedOverride.base === run ? inspectedOverride.run : run;
  const inspected = current.candidates.find((candidate) => candidate.id === inspectedId) ?? null;
  const proposed = current.status === "proposed";
  const wasProposedRef = useRef(proposed);

  const registerInspectButton = useCallback((candidateId: string, button: HTMLButtonElement | null) => {
    if (button) inspectButtonRefs.current.set(candidateId, button);
    else inspectButtonRefs.current.delete(candidateId);
  }, []);

  useEffect(() => {
    bindFocusKindRef.current = null;
    bindManageFocusRef.current = false;
    bindSubmitOriginRef.current = null;
    inspectFocusCandidateRef.current = null;
  }, [projectId, run.id]);

  useEffect(() => {
    const leftProposed = wasProposedRef.current && !proposed;
    wasProposedRef.current = proposed;
    if (leftProposed && isLostFocus(document.activeElement)) {
      outcomeHeadingRef.current?.focus({ preventScroll: true });
    }
  }, [proposed]);

  useEffect(() => {
    if (busy || !bindFocusKindRef.current) return;
    const kind = bindFocusKindRef.current;
    const manageFocus = bindManageFocusRef.current;
    const origin = bindSubmitOriginRef.current;
    bindFocusKindRef.current = null;
    bindManageFocusRef.current = false;
    bindSubmitOriginRef.current = null;
    if (!manageFocus) return;
    const active = document.activeElement;
    const focusSafe = isLostFocus(active) || active === bindButtonRef.current || (origin !== null && active === origin);
    if (!focusSafe) return;
    const target = kind === "success"
      ? (bindingStatusRef.current ?? outcomeHeadingRef.current)
      : bindButtonRef.current;
    target?.focus({ preventScroll: true });
    target?.scrollIntoView?.({ block: "nearest" });
  }, [busy, bindFocusSeq, binding, proposed]);

  useEffect(() => {
    if (busy || inspectingId !== null || !inspectFocusCandidateRef.current) return;
    const candidateId = inspectFocusCandidateRef.current;
    inspectFocusCandidateRef.current = null;
    if (isLostFocus(document.activeElement)) {
      inspectButtonRefs.current.get(candidateId)?.focus({ preventScroll: true });
    }
  }, [busy, inspectingId]);

  const inspect = (candidateId: string) => {
    if (busy || inspectingId !== null || inspectingRef.current) return;
    const button = inspectButtonRefs.current.get(candidateId) ?? null;
    const active = document.activeElement;
    inspectFocusCandidateRef.current = isLostFocus(active) || active === button ? candidateId : null;
    inspectingRef.current = true;
    setInspectedId(candidateId);
    setInspectingId(candidateId);
    const base = run;
    let actionPromise: Promise<unknown> | null = null;
    let result: unknown;
    try {
      result = write(() => {
        actionPromise = api.getRealityRun(run.id).then((fresh) => {
          setInspectedOverride({ base, run: fresh });
          return fresh;
        });
        return actionPromise;
      });
    } catch {
      inspectingRef.current = false;
      setInspectingId(null);
      return;
    }
    const settled = actionPromise
      ? Promise.allSettled([Promise.resolve(result), actionPromise])
      : Promise.resolve(result).catch(() => undefined);
    void settled.finally(() => {
      inspectingRef.current = false;
      setInspectingId(null);
    });
  };
  const bind = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (busy || bindSubmittingRef.current) return;
    const active = document.activeElement;
    const insideBindForm = isLostFocus(active) || Boolean(bindFormRef.current?.contains(active));
    bindManageFocusRef.current = insideBindForm;
    bindSubmitOriginRef.current = insideBindForm ? active : null;
    const candidateMap = current.candidates.map((candidate) => ({ comparisonCandidateId: (mapping[candidate.id] ?? "").trim(), realityCandidateId: candidate.id }));
    bindSubmittingRef.current = true;
    let actionPromise: Promise<unknown> | null = null;
    let result: unknown;
    try {
      result = write(() => {
        actionPromise = api.bindRealityComparison(run.id, { comparisonId: bindComparisonId.trim(), candidateMap }).then((summary) => {
          setBinding(summary);
          return summary;
        });
        return actionPromise;
      });
    } catch {
      bindSubmittingRef.current = false;
      bindFocusKindRef.current = "error";
      setBindFocusSeq((count) => count + 1);
      return;
    }
    const settled = actionPromise
      ? Promise.allSettled([Promise.resolve(result), actionPromise]).then(([writeRes, actRes]) =>
          actRes.status === "fulfilled" && (writeRes.status !== "fulfilled" || writeRes.value !== false),
        )
      : Promise.resolve(result).then((ok) => ok !== false, () => false);
    void settled.then((ok) => {
      bindFocusKindRef.current = ok ? "success" : "error";
      setBindFocusSeq((count) => count + 1);
    }).finally(() => {
      bindSubmittingRef.current = false;
    });
  };
  const importRun = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    setGateError(null);
    const parsed = parseGateProfileInput(gateProfileText);
    if (!parsed.ok) {
      setGateError(parsed.error);
      return;
    }
    const base = run;
    const payload = parsed.gateProfile !== undefined
      ? { comparisonId: importComparisonId.trim(), gateProfile: parsed.gateProfile }
      : { comparisonId: importComparisonId.trim() };
    void write(async () => {
      const fresh = await api.importRealityMeasurements(run.id, payload);
      setInspectedOverride({ base, run: fresh });
      setBinding(null);
    });
  };
  return (
    <>
      <RealityCompareCard run={current} disabled={busy}
        headingRef={outcomeHeadingRef}
        inspectingCandidateId={inspectingId}
        inspectButtonRef={registerInspectButton}
        onCancelRun={current.status === "running" || current.status === "proposed" ? () => write(() => api.cancelRealityRun(run.id)) : undefined}
        onInspectCandidate={(candidate) => inspect(candidate.id)} />
      {inspected ? <CandidateDetail candidate={inspected} loading={inspectingId === inspected.id} /> : null}
      <ComplexityReductionPanel projectId={projectId} run={current} disabled={busy} />
      {proposed ? (
        <details className="cng-disclosure">
          <summary className="cng-disclosure-summary">Bind and import Counterexamples measurements</summary>
          <div className="cng-stack">
            <form ref={bindFormRef} className="cng-form" aria-label={`Bind comparison to ${run.title}`} onSubmit={bind}>
              <label className="cng-field">Comparison ID
                <input className="cng-input" value={bindComparisonId} onChange={(event) => setBindComparisonId(event.target.value)} required />
              </label>
              {run.candidates.map((candidate) => (
                <label key={candidate.id} className="cng-field">Comparison candidate ID for {candidate.label}
                  <input className="cng-input" value={mapping[candidate.id] ?? ""} onChange={(event) => setMapping((values) => ({ ...values, [candidate.id]: event.target.value }))} required />
                </label>
              ))}
              <div className="cng-actions"><button ref={bindButtonRef} type="submit" className="cng-btn" disabled={busy}>Bind comparison</button></div>
              {binding ? (
                <p ref={bindingStatusRef} tabIndex={-1} className="cng-muted cng-field-wide" role="status" aria-label="Reality binding">
                  Bound comparison <span className="cng-mono">{binding.comparisonId}</span> · {binding.state} · digest <span className="cng-mono">{binding.bindingDigest.slice(0, 12)}…</span>
                </p>
              ) : null}
            </form>
            <form className="cng-form" aria-label={`Import measurements for ${run.title}`} onSubmit={importRun}>
              <label className="cng-field">Bound comparison ID
                <input className="cng-input" value={importComparisonId} onChange={(event) => setImportComparisonId(event.target.value)} required />
              </label>
              <div className="cng-field cng-field-wide">
                <label htmlFor={gateProfileId}>Independent gate profile JSON (optional)</label>
                <textarea
                  id={gateProfileId}
                  className="cng-textarea"
                  aria-invalid={gateError ? true : undefined}
                  aria-describedby={gateError ? `${gateProfileHintId} ${gateProfileErrorId}` : gateProfileHintId}
                  value={gateProfileText}
                  onChange={(event) => {
                    setGateProfileText(event.target.value);
                    if (gateError) setGateError(null);
                  }}
                  placeholder='{"unmetered":true,"tests":{...},"migration":{...},"security":{...}}'
                />
                <p id={gateProfileHintId} className="cng-muted">
                  Leave blank only if every mapped candidate already has verified gate results for this binding. Otherwise provide a gate profile JSON to run independent checks before import.
                </p>
              </div>
              {gateError ? <p id={gateProfileErrorId} className="cng-red-txt" role="alert">{gateError}</p> : null}
              <div className="cng-actions"><button type="submit" className="cng-btn cng-btn-primary" disabled={busy}>Import measurements</button></div>
            </form>
          </div>
        </details>
      ) : null}
    </>
  );
}

export function RealityRecords({ projectId, data, write, busy }: { projectId: string; data: CrewRealityProject; write: Write; busy: boolean }): JSX.Element {
  return (
    <div className="cng-section">
      <StartRealityForm projectId={projectId} write={write} busy={busy} />
      {data.runs.length ? data.runs.map((run) => <RealityRunCard key={run.id} projectId={projectId} run={run} write={write} busy={busy} />) : <p>No comparisons yet.</p>}
    </div>
  );
}