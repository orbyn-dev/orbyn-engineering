import { Check, Loader2, RotateCw, X } from "lucide-react";
import { useState } from "react";
import { navigate } from "../../../product/state/route";
import { useWorkspace } from "../../../product/state/workspace";
import { Button } from "../../../ui/controls";
import { BotFace, resolveConfiguredFaceStyle, useCrewFlag, useCrewProfiles } from "../../crew";
import { gateApi, useThreadGate } from "./gateClient";
import { checkLabels } from "./runEvidence";
import "./gate.css";

/**
 * Compact task gate bar inside a thread (`t-gate`, Pass 508): shows check progress (`x-gate-running`),
 * pass (`x-gate-passed`), selected check log (`t-gate-log` / `x-gate-selected`), and failure (`x-gate-error`)
 * with plain exit code and manual-only retry (no automatic retry). Renders nothing while no gate exists.
 */
export function TaskGateBar({ threadId }: { threadId: string }) {
  const { gate, busyAction, actionError, runAction } = useThreadGate(threadId);
  const crewPreview = useCrewFlag();
  const animated = useCrewProfiles((state) => state.global.botAnimations !== "off");
  const projectId = useWorkspace((state) => state.threads[threadId]?.project_id ?? null);
  const reviewerFaceStyle = useCrewProfiles((state) =>
    resolveConfiguredFaceStyle(state.global, projectId ? state.projects[projectId] : undefined, "reviewer"),
  );
  const [logOpen, setLogOpen] = useState(false);
  const client = gateApi();

  if (!gate) return null;

  const openPanel = () => navigate({ name: "pulls", tab: "gate" });
  const openReviewerSetup = () =>
    navigate({ name: "crew", tab: "setup", ...(projectId ? { repo: projectId } : {}) });

  if (gate.kind === "evidence") {
    return (
      <section className="gate-bar" data-state={gate.evidence.status} aria-label="Task gate">
        <div className="gate-bar-row">
          <strong role="status">{checkLabels[gate.evidence.status]}</strong>
          <span className="gate-bar-detail">Automated checks only</span>
          <div className="gate-bar-actions"><Button small tone="quiet" onClick={openPanel}>Gate history</Button></div>
        </div>
      </section>
    );
  }

  if (gate.kind === "running") {
    const activeStep = gate.steps.find((step) => step.status === "running");
    return (
      <section className="gate-bar" data-state="running" aria-label="Task gate">
        <div className="gate-bar-row" role="status">
          <span className="gate-bar-main">
            <BotFace role="reviewer" faceStyle={reviewerFaceStyle} phaseSeed="reviewer" state="working" size={16} animated={animated} />
            <Loader2 size={14} className="spin" aria-hidden />
            {gate.title}
          </span>
          {activeStep ? <span className="gate-bar-detail">{activeStep.label}</span> : null}
          {gate.elapsedLabel ? <span className="gate-elapsed">{gate.elapsedLabel}</span> : null}
          <div className="gate-bar-actions">
            {gate.canCancel !== false ? (
              <Button small tone="quiet" busy={busyAction === "cancel"} disabled={busyAction !== null} onClick={() => void runAction("cancel", () => client.cancel?.(threadId) ?? Promise.resolve())}>
                Cancel review
              </Button>
            ) : null}
            <Button small tone="quiet" onClick={() => navigate({ name: "pulls", tab: "gate" })}>
              History
            </Button>
            <Button small tone="quiet" onClick={openPanel}>
              Gate history
            </Button>
          </div>
        </div>
        {actionError ? <p className="field-error" role="alert">{actionError}</p> : null}
      </section>
    );
  }

  if (gate.kind === "passed") {
    return (
      <section className="gate-bar" data-state="passed" aria-label="Task gate">
        <div className="gate-bar-row" role="status">
          <span className="gate-bar-main">
            <BotFace role="reviewer" faceStyle={reviewerFaceStyle} phaseSeed="reviewer" state="idle" size={16} animated={animated} />
            <Check size={14} aria-hidden />
            {gate.title}
          </span>
          <span className="gate-bar-detail">{gate.summary}</span>
          {gate.elapsedLabel ? <span className="gate-elapsed">{gate.elapsedLabel}</span> : null}
          <div className="gate-bar-actions">
            {gate.canCommit !== false ? (
              <Button small tone="primary" busy={busyAction === "commit"} disabled={busyAction !== null} onClick={() => void runAction("commit", () => client.commit?.(threadId) ?? Promise.resolve())}>
                Commit
              </Button>
            ) : null}
            <Button small tone="quiet" onClick={() => navigate({ name: "pulls", tab: "gate" })}>
              History
            </Button>
            <Button small tone="quiet" onClick={openPanel}>
              Gate history
            </Button>
          </div>
        </div>
        {actionError ? <p className="field-error" role="alert">{actionError}</p> : null}
      </section>
    );
  }

  if (gate.kind === "selected") {
    const selected = gate.findings.find((finding) => finding.id === gate.selectedId) ?? gate.findings[0] ?? null;
    const hasLog = selected?.log !== undefined;
    return (
      <section className="gate-bar" data-state="selected" aria-label="Task gate">
        <div className="gate-bar-row" role="status">
          <BotFace role="reviewer" faceStyle={reviewerFaceStyle} phaseSeed="reviewer" state="idle" size={16} animated={animated} />
          <span className="pill">{gate.statusLabel}</span>
          <span className="gate-bar-detail">{gate.countLabel}</span>
          {selected ? <span className="gate-bar-main">{selected.title}</span> : null}
          {selected && selected.exitCode !== null && selected.exitCode !== undefined ? (
            <span className="gate-exit">exit code {selected.exitCode}</span>
          ) : null}
          <div className="gate-bar-actions">
            {hasLog ? (
              <Button small tone="quiet" aria-expanded={logOpen} onClick={() => setLogOpen((open) => !open)}>
                {logOpen ? "Hide log" : "View log"}
              </Button>
            ) : null}
            <Button small tone="quiet" onClick={() => navigate({ name: "pulls", tab: "gate" })}>
              History
            </Button>
            <Button small tone="quiet" onClick={openPanel}>
              Gate history
            </Button>
          </div>
        </div>
        {logOpen && selected?.log !== undefined ? (
          <pre className="gate-log" tabIndex={0} aria-label="Selected check log">
            {selected.log}
          </pre>
        ) : null}
        {actionError ? <p className="field-error" role="alert">{actionError}</p> : null}
      </section>
    );
  }

  return (
    <section className="gate-bar" data-state="error" aria-label="Task gate">
      <div className="gate-bar-row" role="alert">
        <span className="gate-bar-main">
          <BotFace role="reviewer" faceStyle={reviewerFaceStyle} phaseSeed="reviewer" state="failed" size={16} animated={animated} />
          <X size={14} aria-hidden />
          {gate.title}
        </span>
        {gate.exitCode !== null && gate.exitCode !== undefined ? (
          <span className="gate-exit">exit code {gate.exitCode}</span>
        ) : null}
        <span className="gate-bar-detail">{gate.message?.trim() || "Reviewer model failed to run this check."}</span>
        <div className="gate-bar-actions">
          {crewPreview ? (
            <Button small tone="primary" disabled={busyAction !== null} onClick={openReviewerSetup}>
              Fix Reviewer model
            </Button>
          ) : null}
          {gate.canOpenProviders !== false ? (
            <Button small tone={crewPreview ? "quiet" : "primary"} disabled={busyAction !== null} onClick={() => navigate({ name: "settings", section: "providers" })}>
              Open Providers
            </Button>
          ) : null}
          {gate.canRetry !== false ? (
            <Button
              small
              tone="quiet"
              icon={<RotateCw size={12} aria-hidden />}
              busy={busyAction === "retry"}
              disabled={busyAction !== null}
              onClick={() => void runAction("retry", () => client.retry?.(threadId) ?? Promise.resolve())}
            >
              Retry
            </Button>
          ) : null}
          {gate.canCommitAnyway !== false ? (
            <Button small tone="quiet" busy={busyAction === "commitAnyway"} disabled={busyAction !== null} onClick={() => void runAction("commitAnyway", () => client.commitAnyway?.(threadId) ?? Promise.resolve())}>
              Commit anyway
            </Button>
          ) : null}
          <Button small tone="quiet" onClick={() => navigate({ name: "pulls", tab: "gate" })}>
            History
          </Button>
          <Button small tone="quiet" onClick={openPanel}>
            Gate history
          </Button>
        </div>
      </div>
      {actionError ? <p className="field-error" role="alert">{actionError}</p> : null}
    </section>
  );
}
