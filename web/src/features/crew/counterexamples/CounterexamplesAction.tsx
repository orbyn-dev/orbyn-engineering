import { Activity } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type ChangeEvent } from "react";
import { createPortal } from "react-dom";
import { ApiFailure } from "../../../api/client";
import type { CounterexampleRun } from "../../../generated/CounterexampleRun";
import type { CounterexampleScenario } from "../../../generated/CounterexampleScenario";
import { forgetKept } from "../../../lib/keptData";
import { useAsync } from "../../../lib/useAsync";
import { useConnection } from "../../../product/state/connection";
import { Button, IconButton } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { counterexamplesApi } from "./api";
import {
  clearUntouchedCompare,
  emptyCompare,
  splitList,
  type CandidateField,
  type CompareFieldKey,
  type CompareForm,
} from "./comparisonDraft";
import { comparisonPill, fixtureName } from "./comparisonText";
import { useSubmitButtonFocus } from "./useSubmitButtonFocus";
import "./counterexamples.css";

const POLL_MS = 900;

function scopeFor(status: string): string {
  if (status === "verified") return "is-ok";
  if (status === "dismissed") return "is-idle";
  if (status === "escalated" || status === "stale" || status === "preExisting") return "is-warn";
  return "is-fail";
}

function findingLabel(status: string): string {
  if (status === "preExisting") return "Pre-existing";
  if (status === "escalated") return "Needs you";
  if (status === "stale") return "Needs replay";
  return status.charAt(0).toUpperCase() + status.slice(1);
}

function scenarioLabel(status: string): string {
  if (status === "active") return "Active";
  if (status === "draft") return "Draft";
  if (status === "retired") return "Retired";
  return "Superseded";
}

function scenarioRole(status: string): string {
  if (status === "active") return "is-ok";
  if (status === "draft") return "is-warn";
  return "is-idle";
}

/** One composer action for Counterexamples, beside Explore consequences: scenarios, bounded runs and findings. */
export function CounterexamplesAction({ projectId, threadId, menu = false }: { projectId: string; threadId: string; menu?: boolean }) {
  const [open, setOpen] = useState(false);
  const remote = useConnection((state) => state.remote);
  if (remote) return null;
  return (
    <>
      {menu ? (
        <button type="button" role="menuitem" className="composer-plus-item" aria-label="Counterexamples" aria-haspopup="dialog" title="Counterexamples" onClick={() => setOpen(true)}>
          <Activity size={17} aria-hidden />
          <span className="composer-plus-label">Counterexamples</span>
        </button>
      ) : (
        <IconButton label="Counterexamples" aria-haspopup="dialog" onClick={() => setOpen(true)}>
          <Activity size={16} aria-hidden="true" />
        </IconButton>
      )}
      {open
        ? createPortal(
            <CounterexamplesDialog
              key={JSON.stringify([projectId, threadId])}
              projectId={projectId}
              threadId={threadId}
              onClose={() => setOpen(false)}
            />,
            document.body,
          )
        : null}
    </>
  );
}

function CounterexamplesDialog({ projectId, threadId, onClose }: { projectId: string; threadId: string; onClose(): void }) {
  const api = useMemo(() => counterexamplesApi(projectId), [projectId]);
  const offline = useConnection((state) => state.offline);
  const serviceDown = useConnection((state) => state.serviceDown);
  const disconnected = offline || serviceDown;
  const [busy, setBusy] = useState<string | null>(null);
  const busyRef = useRef(false);
  const mountedRef = useRef(true);
  const [authCleared, setAuthCleared] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [compare, setCompare] = useState<CompareForm>(emptyCompare);
  const touchedSinceSubmitRef = useRef<Set<CompareFieldKey>>(new Set());
  const read = useAsync(`counterexamples:${projectId}`, (signal) => api.list(signal), { keep: true });
  const { reload } = read;
  const authFailed = read.status === "error" && (read.error.status === 401 || read.error.status === 403);
  const hideProject = authFailed || (authCleared && read.status !== "ready");
  const project = hideProject ? null : (read.data ?? null);
  const actionsDisabled = disconnected || read.status === "error" || busy !== null;
  const liveRun = project?.runs.find((run) => run.status === "running" || run.status === "proposed") ?? null;
  const liveComparison = project?.comparisons.find((view) => view.comparison.state === "running") ?? null;
  const submitComparisonDisabled = actionsDisabled || !!liveRun || !!liveComparison;

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  useEffect(() => {
    if (authFailed) {
      forgetKept(`counterexamples:${projectId}`);
      setAuthCleared(true);
    } else if (read.status === "ready") {
      setAuthCleared(false);
    }
  }, [authFailed, projectId, read.status]);

  const wasDisconnected = useRef(disconnected);
  useEffect(() => {
    const previouslyDisconnected = wasDisconnected.current;
    wasDisconnected.current = disconnected;
    if (previouslyDisconnected && !disconnected) {
      void reload();
    }
  }, [disconnected, reload]);

  useEffect(() => {
    if (disconnected || read.status === "error" || read.refreshing) return;
    if (!liveRun && !liveComparison) return;
    const timer = setTimeout(() => {
      void reload();
    }, POLL_MS);
    return () => clearTimeout(timer);
  }, [disconnected, liveRun, liveComparison, read.refreshing, reload, read.status]);
  const scenarios = useMemo(() => {
    const latest = new Map<string, CounterexampleScenario>();
    for (const scenario of project?.scenarios ?? []) {
      const held = latest.get(scenario.id);
      if (!held || scenario.version > held.version) latest.set(scenario.id, scenario);
    }
    return [...latest.values()].sort((left, right) => right.updatedAt.localeCompare(left.updatedAt));
  }, [project?.scenarios]);
  const titleOf = (id: string) => project?.scenarios.find((scenario) => scenario.id === id)?.title ?? id;
  const activeScenarios = scenarios.filter((scenario) => scenario.status === "active");
  const selectedScenarioId = compare.scenarioId || activeScenarios[0]?.id || "";
  const showComparisonForm =
    project !== null &&
    activeScenarios.length > 0 &&
    project.runner.available &&
    Boolean(project.runner.capabilities?.supportsVariants);
  const {
    buttonRef: submitButtonRef,
    markActivated: markSubmitActivated,
    markSubmissionStarted: markSubmitStarted,
  } = useSubmitButtonFocus(submitComparisonDisabled, showComparisonForm);
  const handleScenarioChange = (event: ChangeEvent<HTMLSelectElement>) => {
    touchedSinceSubmitRef.current.add("scenarioId");
    setCompare((current) => ({ ...current, scenarioId: event.target.value }));
  };

  const acceptScenario = async (scenario: CounterexampleScenario) => {
    if (busyRef.current || actionsDisabled) return;
    busyRef.current = true;
    setBusy(`accept:${scenario.id}`);
    setError(null);
    try {
      await api.acceptScenario(scenario.id, { digest: scenario.digest });
      if (mountedRef.current) void reload();
    } catch (failure) {
      if (mountedRef.current) {
        setError(failure instanceof ApiFailure ? failure.message : "Couldn’t accept the scenario.");
      }
    } finally {
      busyRef.current = false;
      if (mountedRef.current) setBusy(null);
    }
  };

  const runScenario = async (scenario: CounterexampleScenario) => {
    if (busyRef.current || actionsDisabled) return;
    busyRef.current = true;
    setBusy(scenario.id);
    setError(null);
    try {
      await api.startRun(scenario.id, { digest: scenario.digest, threadId });
      if (mountedRef.current) void reload();
    } catch (failure) {
      if (mountedRef.current) {
        setError(failure instanceof ApiFailure ? failure.message : "Couldn’t start the run.");
      }
    } finally {
      busyRef.current = false;
      if (mountedRef.current) setBusy(null);
    }
  };

  const cancelComparison = async (id: string) => {
    if (busyRef.current || actionsDisabled) return;
    busyRef.current = true;
    setBusy(`comparison:${id}`);
    setError(null);
    try {
      await api.cancelComparison(id);
      if (mountedRef.current) void reload();
    } catch (failure) {
      if (mountedRef.current) {
        setError(failure instanceof ApiFailure ? failure.message : "Couldn’t stop the comparison.");
      }
    } finally {
      busyRef.current = false;
      if (mountedRef.current) setBusy(null);
    }
  };

  const startComparison = async () => {
    if (busyRef.current || actionsDisabled) return;
    const scenario = activeScenarios.find((one) => one.id === selectedScenarioId);
    if (!scenario) {
      setError("Choose an active scenario to compare.");
      return;
    }
    if (!compare.a.label.trim() || !compare.b.label.trim() || !compare.a.revision.trim() || !compare.b.revision.trim()) {
      setError("Each candidate needs a label and a frozen revision.");
      return;
    }
    const submitted: CompareForm = {
      scenarioId: compare.scenarioId,
      a: { ...compare.a },
      b: { ...compare.b },
    };
    touchedSinceSubmitRef.current.clear();
    markSubmitStarted();
    busyRef.current = true;
    setBusy("compare");
    setError(null);
    try {
      await api.compareStart({
        scenarioId: scenario.id,
        digest: scenario.digest,
        candidates: [
          {
            id: "candidate-a",
            label: submitted.a.label.trim(),
            paths: splitList(submitted.a.paths),
            behaviors: splitList(submitted.a.behaviors),
            revision: submitted.a.revision.trim(),
          },
          {
            id: "candidate-b",
            label: submitted.b.label.trim(),
            paths: splitList(submitted.b.paths),
            behaviors: splitList(submitted.b.behaviors),
            revision: submitted.b.revision.trim(),
          },
        ],
        threadId,
      });
      if (mountedRef.current) {
        const touched = new Set(touchedSinceSubmitRef.current);
        setCompare((current) => clearUntouchedCompare(current, submitted, touched));
        void reload();
      }
    } catch (failure) {
      if (mountedRef.current) {
        setError(failure instanceof ApiFailure ? failure.message : "Couldn’t start the comparison.");
      }
    } finally {
      busyRef.current = false;
      if (mountedRef.current) setBusy(null);
    }
  };

  const cancelRun = async (run: CounterexampleRun) => {
    if (busyRef.current || actionsDisabled) return;
    busyRef.current = true;
    setBusy(run.id);
    setError(null);
    try {
      await api.cancelRun(run.id);
      if (mountedRef.current) void reload();
    } catch (failure) {
      if (mountedRef.current) {
        setError(failure instanceof ApiFailure ? failure.message : "Couldn’t stop the run.");
      }
    } finally {
      busyRef.current = false;
      if (mountedRef.current) setBusy(null);
    }
  };

  return (
    <Dialog className="ce-dialog" title="Counterexamples" onClose={onClose} showClose>
      <p>Executable scenarios, bounded exploration and findings for this conversation. No run merges, publishes or changes permissions.</p>
      {read.status === "loading" ? <p role="status">Checking Counterexamples…</p> : null}
      {disconnected ? (
        <div role="status" className="ce-banner">
          {offline
            ? "You are offline. Reconnect to refresh or run Counterexamples."
            : "The local service is unavailable. Reconnect to refresh or run Counterexamples."}
        </div>
      ) : null}
      {read.status === "error" ? (
        <div role="alert" className="ce-banner">
          {read.error.message || "Couldn’t read Counterexamples."}{" "}
          <Button small tone="quiet" onClick={() => void read.reloadNow()}>Retry</Button>
        </div>
      ) : null}
      {error ? <div role="alert" className="ce-banner">{error}</div> : null}
      {project ? (
        <>
          {project.runner.available && project.runner.capabilities ? (
            <p className="ce-note">
              {`Runner ${project.runner.capabilities.name} ${project.runner.capabilities.version} · up to ${project.runner.capabilities.maxSchedules} schedules · ${Math.round(Number(project.runner.capabilities.budgetMs) / 1000)} s replay budget`}
            </p>
          ) : (
            <div role="alert" className="ce-banner">
              {`Runner unavailable. ${project.runner.reason ?? "No approved runner is configured on this device."} Nothing runs and nothing passes until one is verified.`}
            </div>
          )}
          {liveRun ? (
            <div className="ce-row" role="status">
              <div>
                <b>{`Running ${titleOf(liveRun.scenarioId)}…`}</b>
                <small>Bounded schedules only. The run ends inconclusive if it is stopped or loses its runner.</small>
              </div>
              <div className="ce-row-actions">
                <Button
                  small
                  tone="quiet"
                  aria-label={`${busy === liveRun.id ? "Stopping…" : "Stop"} ${titleOf(liveRun.scenarioId)}`}
                  onClick={() => void cancelRun(liveRun)}
                  disabled={actionsDisabled}
                >
                  {busy === liveRun.id ? "Stopping…" : "Stop"}
                </Button>
              </div>
            </div>
          ) : null}
          <section className="ce-section" aria-label="Scenarios">
            <h3>Scenarios</h3>
            {scenarios.length === 0 ? (
              <p className="ce-note">No scenarios yet. A scenario starts from an explicit correction or an accepted decision; nothing is inferred into a rule.</p>
            ) : (
              <ul className="ce-list">
                {scenarios.map((scenario) => (
                  <li key={scenario.id} className="ce-row">
                    <div>
                      <b>{scenario.title}</b>
                      <small>{`v${scenario.version} · ${fixtureName(scenario.spec.fixture)} · ${scenario.spec.steps.length} steps`}</small>
                    </div>
                    <div className="ce-row-actions">
                      <span className={`ce-pill ${scenarioRole(scenario.status)}`}>{scenarioLabel(scenario.status)}</span>
                      {scenario.status === "draft" ? (
                        <Button
                          small
                          tone="secondary"
                          aria-label={`${busy === `accept:${scenario.id}` ? "Accepting…" : "Accept"} ${scenario.title}`}
                          disabled={actionsDisabled}
                          onClick={() => void acceptScenario(scenario)}
                        >
                          {busy === `accept:${scenario.id}` ? "Accepting…" : "Accept"}
                        </Button>
                      ) : null}
                      <Button
                        small
                        tone="secondary"
                        aria-label={`${busy === scenario.id ? "Starting…" : liveRun?.scenarioId === scenario.id ? "Running" : "Run"} ${scenario.title}`}
                        title={
                          scenario.status === "draft"
                            ? "A person accepts a draft before it can run."
                            : liveComparison && !liveRun
                              ? "Finish or cancel the running comparison before starting a run."
                              : undefined
                        }
                        disabled={
                          actionsDisabled ||
                          !project.runner.available ||
                          scenario.status !== "active" ||
                          !!liveRun ||
                          !!liveComparison
                        }
                        onClick={() => void runScenario(scenario)}
                      >
                        {busy === scenario.id ? "Starting…" : liveRun?.scenarioId === scenario.id ? "Running" : "Run"}
                      </Button>
                    </div>
                  </li>
                ))}
              </ul>
            )}
          </section>
          <section className="ce-section" aria-label="Comparisons">
            <h3>Comparisons</h3>
            {project.comparisons.length === 0 ? (
              <p className="ce-note">
                No comparisons yet. A comparison replays one schedule against the shared base, A, B and A + B; only choosing a fix records a rule.
              </p>
            ) : (
              <ul className="ce-list">
                {project.comparisons.map((view) => {
                  const comparison = view.comparison;
                  const pill = comparisonPill(view);
                  const detail =
                    comparison.error ??
                    comparison.classificationReason ??
                    (comparison.answer
                      ? `Answered: ${comparison.answer.choice}`
                      : `v${comparison.scenarioVersion} · ${comparison.versions.length} versions recorded`);
                  return (
                    <li key={comparison.id} className="ce-row">
                      <div>
                        <b>{comparison.title}</b>
                        <small>{detail}</small>
                      </div>
                      <div className="ce-row-actions">
                        <span className={`ce-pill ${pill.tone}`}>{pill.label}</span>
                        {comparison.state === "running" ? (
                          <Button
                            small
                            tone="quiet"
                            aria-label={`${busy === `comparison:${comparison.id}` ? "Stopping…" : "Stop"} ${comparison.title}`}
                            onClick={() => void cancelComparison(comparison.id)}
                            disabled={actionsDisabled}
                          >
                            {busy === `comparison:${comparison.id}` ? "Stopping…" : "Stop"}
                          </Button>
                        ) : null}
                      </div>
                    </li>
                  );
                })}
              </ul>
            )}
            {activeScenarios.length === 0 ? (
              <p className="ce-note">Accept or create an active scenario before starting a comparison.</p>
            ) : !project.runner.available || !project.runner.capabilities?.supportsVariants ? (
              <p className="ce-note">
                {project.runner.available
                  ? "The configured runner cannot build the shared base, A, B and A + B variants, so comparisons are unavailable."
                  : "Comparisons need an available variant-capable runner."}
              </p>
            ) : (
              <form
                className="ce-form"
                aria-label="Start a comparison"
                onSubmit={(event) => {
                  event.preventDefault();
                  void startComparison();
                }}
              >
                <label>
                  Scenario
                  <select value={selectedScenarioId} onChange={handleScenarioChange}>
                    {activeScenarios.map((one) => (
                      <option key={one.id} value={one.id}>{`v${one.version} · ${one.title}`}</option>
                    ))}
                  </select>
                </label>
                <div className="ce-form-row">
                  {(["a", "b"] as const).map((side) => {
                    const candidate = compare[side];
                    const update = (field: CandidateField, value: string) => {
                      touchedSinceSubmitRef.current.add(`${side}.${field}`);
                      setCompare((current) => ({ ...current, [side]: { ...current[side], [field]: value } }));
                    };
                    return (
                      <fieldset key={side}>
                        <legend>{side === "a" ? "Candidate A" : "Candidate B"}</legend>
                        <label>
                          Label
                          <input value={candidate.label} onChange={(event) => update("label", event.target.value)} required />
                        </label>
                        <label>
                          Frozen revision
                          <input
                            value={candidate.revision}
                            onChange={(event) => update("revision", event.target.value)}
                            placeholder="commit or ref"
                            required
                          />
                        </label>
                        <label>
                          Repository paths
                          <input
                            value={candidate.paths}
                            onChange={(event) => update("paths", event.target.value)}
                            placeholder="comma separated"
                          />
                        </label>
                        <label>
                          Behavior scopes
                          <input
                            value={candidate.behaviors}
                            onChange={(event) => update("behaviors", event.target.value)}
                            placeholder="reviews.identity"
                          />
                        </label>
                      </fieldset>
                    );
                  })}
                </div>
                <div>
                  <Button
                    ref={submitButtonRef}
                    small
                    tone="secondary"
                    type="submit"
                    disabled={submitComparisonDisabled}
                    onClick={markSubmitActivated}
                  >
                    {busy === "compare" ? "Starting…" : "Start comparison"}
                  </Button>
                </div>
              </form>
            )}
          </section>
          <section className="ce-section" aria-label="Findings">
            <h3>Findings</h3>
            {project.findings.length === 0 ? (
              <p className="ce-note">No finding is recorded. A pass creates no finding, and an inconclusive observation is never a pass.</p>
            ) : (
              <ul className="ce-list">
                {project.findings.map((finding) => (
                  <li key={finding.id} className="ce-row">
                    <div>
                      <b>{finding.title}</b>
                      <small>{finding.summary}</small>
                    </div>
                    <div className="ce-row-actions">
                      <span className={`ce-pill ${scopeFor(finding.state)}`}>{findingLabel(finding.state)}</span>
                    </div>
                  </li>
                ))}
              </ul>
            )}
          </section>
        </>
      ) : null}
    </Dialog>
  );
}
