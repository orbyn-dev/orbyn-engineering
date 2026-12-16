import { Activity } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { createPortal } from "react-dom";
import { ApiFailure } from "../../../api/client";
import type { CounterexampleRun } from "../../../generated/CounterexampleRun";
import type { CounterexampleScenario } from "../../../generated/CounterexampleScenario";
import { useAsync } from "../../../lib/useAsync";
import { useConnection } from "../../../product/state/connection";
import { Button, IconButton } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { counterexamplesApi } from "./api";
import { fixtureName } from "./comparisonText";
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
export function CounterexamplesAction({ projectId, threadId }: { projectId: string; threadId: string }) {
  const [open, setOpen] = useState(false);
  const remote = useConnection((state) => state.remote);
  if (remote) return null;
  return (
    <>
      <IconButton label="Counterexamples" aria-haspopup="dialog" onClick={() => setOpen(true)}>
        <Activity size={16} aria-hidden="true" />
      </IconButton>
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
  const [tick, setTick] = useState(0);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const read = useAsync(`counterexamples:${projectId}:${tick}`, (signal) => api.list(signal), { keep: true });
  const project = read.data ?? null;
  const liveRun = project?.runs.find((run) => run.status === "running" || run.status === "proposed") ?? null;
  useEffect(() => {
    if (!liveRun) return;
    const timer = setTimeout(() => setTick((value) => value + 1), POLL_MS);
    return () => clearTimeout(timer);
  }, [liveRun, tick]);
  const scenarios = useMemo(() => {
    const latest = new Map<string, CounterexampleScenario>();
    for (const scenario of project?.scenarios ?? []) {
      const held = latest.get(scenario.id);
      if (!held || scenario.version > held.version) latest.set(scenario.id, scenario);
    }
    return [...latest.values()].sort((left, right) => right.updatedAt.localeCompare(left.updatedAt));
  }, [project?.scenarios]);
  const titleOf = (id: string) => project?.scenarios.find((scenario) => scenario.id === id)?.title ?? id;

  const runScenario = async (scenario: CounterexampleScenario) => {
    if (busy) return;
    setBusy(scenario.id);
    setError(null);
    try {
      await api.startRun(scenario.id, { digest: scenario.digest, threadId });
      setTick((value) => value + 1);
    } catch (failure) {
      setError(failure instanceof ApiFailure ? failure.message : "Couldn’t start the run.");
    } finally {
      setBusy(null);
    }
  };

  const cancelRun = async (run: CounterexampleRun) => {
    if (busy) return;
    setBusy(run.id);
    setError(null);
    try {
      await api.cancelRun(run.id);
      setTick((value) => value + 1);
    } catch (failure) {
      setError(failure instanceof ApiFailure ? failure.message : "Couldn’t stop the run.");
    } finally {
      setBusy(null);
    }
  };

  return (
    <Dialog className="ce-dialog" title="Counterexamples" onClose={onClose} showClose>
      <p>Executable scenarios, bounded exploration and findings for this conversation. No run merges, publishes or changes permissions.</p>
      {read.status === "loading" ? <p role="status">Checking Counterexamples…</p> : null}
      {read.status === "error" ? (
        <div role="alert" className="ce-banner">
          Couldn’t read Counterexamples. {" "}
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
                <Button small tone="quiet" onClick={() => void cancelRun(liveRun)} disabled={busy === liveRun.id}>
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
                      <Button
                        small
                        tone="secondary"
                        title={scenario.status === "draft" ? "A person accepts a draft before it can run." : undefined}
                        disabled={!project.runner.available || scenario.status !== "active" || !!liveRun || busy !== null}
                        onClick={() => void runScenario(scenario)}
                      >
                        {busy === scenario.id ? "Starting…" : liveRun ? "Running" : "Run"}
                      </Button>
                    </div>
                  </li>
                ))}
              </ul>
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
