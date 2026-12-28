import { useRef, useState, type FormEvent, type JSX } from "react";
import type { CrewRealityCandidate } from "../../../generated/CrewRealityCandidate";
import type { CrewRealityProject } from "../../../generated/CrewRealityProject";
import type { CrewRealityRun } from "../../../generated/CrewRealityRun";
import type { GateProfile } from "../../../generated/GateProfile";
import type { RealityBindingSummary } from "../../../generated/RealityBindingSummary";
import type { StartRealityRunRequest } from "../../../generated/StartRealityRunRequest";
import { crewNextGenApi } from "./api";
import { RealityCompareCard } from "./RealityCompareCard";
import "./nextgen.css";

type Write = (action: () => Promise<unknown>) => unknown | Promise<unknown>;
const splitInputs = (form: FormData, key: string) => form.getAll(key).map((value) => String(value).trim());
const gateText = (value: boolean | undefined) => value === undefined ? "N/A" : value ? "Pass" : "Fail";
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

function CandidateDetail({ candidate }: { candidate: CrewRealityCandidate }): JSX.Element {
  const metrics = Object.entries(candidate.metrics);
  return (
    <div className="cng-detail" role="region" aria-label={`Inspected candidate ${candidate.label}`}>
      <div className="cng-line">
        <strong className="cng-lead">{candidate.label}</strong>
        <span className="cng-tag cng-tag-muted">{candidate.status}</span>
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
  const [inspectedId, setInspectedId] = useState<string | null>(null);
  const [inspectedOverride, setInspectedOverride] = useState<{ base: CrewRealityRun; run: CrewRealityRun } | null>(null);
  const [binding, setBinding] = useState<RealityBindingSummary | null>(null);
  const [bindComparisonId, setBindComparisonId] = useState("");
  const [mapping, setMapping] = useState<Record<string, string>>({});
  const [importComparisonId, setImportComparisonId] = useState("");
  const [gateProfileText, setGateProfileText] = useState("");
  const [gateError, setGateError] = useState<string | null>(null);
  const current = inspectedOverride && inspectedOverride.base === run ? inspectedOverride.run : run;
  const inspected = current.candidates.find((candidate) => candidate.id === inspectedId) ?? null;
  const proposed = current.status === "proposed";
  const inspect = (candidateId: string) => {
    setInspectedId(candidateId);
    const base = run;
    void write(async () => {
      const fresh = await api.getRealityRun(run.id);
      setInspectedOverride({ base, run: fresh });
    });
  };
  const bind = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const candidateMap = current.candidates.map((candidate) => ({ comparisonCandidateId: (mapping[candidate.id] ?? "").trim(), realityCandidateId: candidate.id }));
    void write(async () => { setBinding(await api.bindRealityComparison(run.id, { comparisonId: bindComparisonId.trim(), candidateMap })); });
  };
  const importRun = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    setGateError(null);
    let gateProfile: GateProfile | undefined;
    if (gateProfileText.trim()) {
      try { gateProfile = JSON.parse(gateProfileText) as GateProfile; } catch { setGateError("Gate profile must be valid JSON."); return; }
    }
    const base = run;
    void write(async () => {
      const fresh = await api.importRealityMeasurements(run.id, { comparisonId: importComparisonId.trim(), ...(gateProfile ? { gateProfile } : {}) });
      setInspectedOverride({ base, run: fresh });
      setBinding(null);
    });
  };
  return (
    <>
      <RealityCompareCard run={current} disabled={busy}
        onCancelRun={current.status === "running" || current.status === "proposed" ? () => write(() => api.cancelRealityRun(run.id)) : undefined}
        onInspectCandidate={(candidate) => inspect(candidate.id)} />
      {inspected ? <CandidateDetail candidate={inspected} /> : null}
      {proposed ? (
        <details className="cng-disclosure">
          <summary className="cng-disclosure-summary">Bind and import Counterexamples measurements</summary>
          <div className="cng-stack">
            <form className="cng-form" aria-label={`Bind comparison to ${run.title}`} onSubmit={bind}>
              <label className="cng-field">Comparison ID
                <input className="cng-input" value={bindComparisonId} onChange={(event) => setBindComparisonId(event.target.value)} required />
              </label>
              {run.candidates.map((candidate) => (
                <label key={candidate.id} className="cng-field">Comparison candidate ID for {candidate.label}
                  <input className="cng-input" value={mapping[candidate.id] ?? ""} onChange={(event) => setMapping((values) => ({ ...values, [candidate.id]: event.target.value }))} required />
                </label>
              ))}
              <div className="cng-actions"><button type="submit" className="cng-btn" disabled={busy}>Bind comparison</button></div>
              {binding ? (
                <p className="cng-muted" role="status" aria-label="Reality binding">
                  Bound comparison <span className="cng-mono">{binding.comparisonId}</span> · {binding.state} · digest <span className="cng-mono">{binding.bindingDigest.slice(0, 12)}…</span>
                </p>
              ) : null}
            </form>
            <form className="cng-form" aria-label={`Import measurements for ${run.title}`} onSubmit={importRun}>
              <label className="cng-field">Bound comparison ID
                <input className="cng-input" value={importComparisonId} onChange={(event) => setImportComparisonId(event.target.value)} required />
              </label>
              <label className="cng-field">Independent gate profile JSON (optional)
                <textarea className="cng-textarea" value={gateProfileText} onChange={(event) => setGateProfileText(event.target.value)} placeholder='{"unmetered":true,"tests":{...},"migration":{...},"security":{...}}' />
              </label>
              {gateError ? <p className="cng-red-txt" role="alert">{gateError}</p> : null}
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