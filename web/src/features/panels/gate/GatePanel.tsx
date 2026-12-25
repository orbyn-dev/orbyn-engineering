import { AlertTriangle, Check, Info, Loader2, RotateCw, X } from "lucide-react";
import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { parseFileLocation } from "../../../product/state/navigation/codeNavigation";
import { navigate } from "../../../product/state/route";
import { SemReviewCertificate } from "../../../product/sem/SemReviewCertificate";
import { useWorkspace } from "../../../product/state/workspace";
import { Empty } from "../../../product/ui/states";
import { Button } from "../../../ui/controls";
import { BotFace, resolveConfiguredFaceStyle, useCrewFlag, useCrewProfiles, type BotFaceStyle } from "../../crew";
import { openThreadFileInCode } from "../files/openInEditor";
import { gateApi, notifyGateChanged, useThreadGate } from "./gateClient";
import type { GateFinding, GateFindingSeverity, GateStep, ThreadGateState } from "./gateTypes";
import { checkLabels, checkReasons } from "./runEvidence";
import "./gate.css";

const SEVERITY_LABEL: Record<GateFindingSeverity, string> = {
  high: "High",
  medium: "Medium",
  low: "Low",
};

function StepIcon({ status }: { status: GateStep["status"] }) {
  if (status === "done") return <Check size={14} aria-hidden />;
  if (status === "running") return <Loader2 size={14} className="spin" aria-hidden />;
  return null;
}

function FindingCard({
  finding,
  selected,
  busyAction,
  onSelect,
  onOpenLocation,
  onApplyFix,
  onDismiss,
  onKeyDown,
  buttonRef,
}: {
  finding: GateFinding;
  selected: boolean;
  busyAction: string | null;
  onSelect(): void;
  onOpenLocation?(): void;
  onApplyFix?(): void;
  onDismiss?(): void;
  onKeyDown(event: KeyboardEvent<HTMLButtonElement>): void;
  buttonRef(element: HTMLButtonElement | null): void;
}) {
  const Icon = finding.severity === "high" ? AlertTriangle : Info;
  return (
    <li className="gate-finding" data-selected={selected || undefined}>
      <button
        ref={buttonRef}
        type="button"
        className="gate-finding-select"
        aria-pressed={selected}
        onClick={onSelect}
        onKeyDown={onKeyDown}
      >
        <span className="gate-sev" data-severity={finding.severity}>
          <Icon size={13} aria-hidden />
          {SEVERITY_LABEL[finding.severity]}
        </span>
        <span className="gate-finding-title">{finding.title}</span>
        {finding.location ? <span className="gate-loc">{finding.location}</span> : null}
        {finding.exitCode !== null && finding.exitCode !== undefined ? (
          <span className="gate-exit">exit code {finding.exitCode}</span>
        ) : null}
      </button>
      {selected && finding.hunk ? (
        <div className="gate-hunk" role="group" aria-label={finding.hunk.header ?? "Suggested fix"}>
          <div className="gate-hunk-head">{finding.hunk.header ?? "Suggested fix"}</div>
          {finding.hunk.removed ? (
            <div className="gate-hunk-del">
              <span>{finding.hunk.removed.line}</span>
              <span>−</span>
              <span>{finding.hunk.removed.text}</span>
            </div>
          ) : null}
          {finding.hunk.added ? (
            <div className="gate-hunk-add">
              <span>{finding.hunk.added.line}</span>
              <span>+</span>
              <span>{finding.hunk.added.text}</span>
            </div>
          ) : null}
        </div>
      ) : null}
      {selected && finding.log !== undefined ? (
        <pre className="gate-log" tabIndex={0} aria-label="Check log">
          {finding.log}
        </pre>
      ) : null}
      {selected && (onOpenLocation || onApplyFix || onDismiss) ? (
        <div className="gate-actions">
          {onOpenLocation ? (
            <Button small tone="quiet" onClick={onOpenLocation}>
              Open in Code
            </Button>
          ) : null}
          {onApplyFix ? (
            <Button small tone="primary" busy={busyAction === `apply:${finding.id}`} disabled={busyAction !== null} onClick={onApplyFix}>
              Apply fix
            </Button>
          ) : null}
          {onDismiss ? (
            <Button small tone="quiet" busy={busyAction === `dismiss:${finding.id}`} disabled={busyAction !== null} onClick={onDismiss}>
              Dismiss
            </Button>
          ) : null}
        </div>
      ) : null}
    </li>
  );
}

function SelectedFindings({
  threadId,
  gate,
  busyAction,
  animated,
  reviewerFaceStyle,
  runAction,
}: {
  threadId: string;
  gate: Extract<ThreadGateState, { kind: "selected" }>;
  busyAction: string | null;
  animated: boolean;
  reviewerFaceStyle: BotFaceStyle;
  runAction(name: string, fn: (() => Promise<void>) | undefined): Promise<void>;
}) {
  const [selectedId, setSelectedId] = useState<string | null>(gate.selectedId ?? gate.findings[0]?.id ?? null);
  const refs = useRef(new Map<string, HTMLButtonElement | null>());
  const selectSeq = useRef(0);
  const activeThreadRef = useRef(threadId);
  activeThreadRef.current = threadId;

  useEffect(() => {
    setSelectedId(gate.selectedId ?? gate.findings[0]?.id ?? null);
  }, [gate.selectedId, gate.findings]);

  const client = gateApi();
  const choose = (id: string) => {
    setSelectedId(id);
    if (!client.selectFinding) return;
    const seq = ++selectSeq.current;
    const startedThread = threadId;
    void client.selectFinding(threadId, id).then(
      () => {
        if (activeThreadRef.current === startedThread && selectSeq.current === seq) notifyGateChanged();
      },
      () => undefined,
    );
  };

  const onKeyDown = (index: number, event: KeyboardEvent<HTMLButtonElement>) => {
    const count = gate.findings.length;
    if (count === 0) return;
    const nextIndex =
      event.key === "ArrowDown" ? (index + 1) % count
      : event.key === "ArrowUp" ? (index - 1 + count) % count
      : event.key === "Home" ? 0
      : event.key === "End" ? count - 1
      : -1;
    if (nextIndex < 0) return;
    event.preventDefault();
    const target = gate.findings[nextIndex];
    if (!target) return;
    choose(target.id);
    refs.current.get(target.id)?.focus();
  };

  return (
    <>
      <div className="gate-head" role="status">
        <BotFace role="reviewer" faceStyle={reviewerFaceStyle} phaseSeed="reviewer" state="idle" size={24} halo animated={animated} />
        <span className="pill">{gate.statusLabel}</span>
        <span className="gate-count">{gate.countLabel}</span>
      </div>
      <ul className="gate-findings" aria-label="Gate findings">
        {gate.findings.map((finding, index) => {
          const parsedLoc = finding.location ? parseFileLocation(finding.location) : null;
          const canOpenLoc = Boolean(parsedLoc && parsedLoc.path && /[/.]/.test(parsedLoc.path));
          return (
            <FindingCard
              key={finding.id}
              finding={finding}
              selected={finding.id === selectedId}
              busyAction={busyAction}
              onSelect={() => choose(finding.id)}
              onOpenLocation={
                canOpenLoc && parsedLoc
                  ? () =>
                      void openThreadFileInCode(threadId, parsedLoc.path, {
                        line: parsedLoc.line,
                        endLine: parsedLoc.endLine,
                        column: parsedLoc.column,
                        basis: "repository",
                      })
                  : undefined
              }
              onApplyFix={client.applyFix ? () => void runAction(`apply:${finding.id}`, () => client.applyFix!(threadId, finding.id)) : undefined}
              onDismiss={client.dismissFinding ? () => void runAction(`dismiss:${finding.id}`, () => client.dismissFinding!(threadId, finding.id)) : undefined}
              onKeyDown={(event) => onKeyDown(index, event)}
              buttonRef={(element) => {
                if (element) refs.current.set(finding.id, element);
                else refs.current.delete(finding.id);
              }}
            />
          );
        })}
      </ul>
      {gate.canCommitAnyway || gate.canAskAgentFix ? (
        <div className="gate-actions">
          {gate.canCommitAnyway ? (
            <Button tone="quiet" busy={busyAction === "commitAnyway"} disabled={busyAction !== null} onClick={() => void runAction("commitAnyway", () => client.commitAnyway?.(threadId) ?? Promise.resolve())}>
              Commit anyway
            </Button>
          ) : null}
          {gate.canAskAgentFix ? (
            <Button tone="primary" busy={busyAction === "askAgentFix"} disabled={busyAction !== null} onClick={() => void runAction("askAgentFix", () => client.askAgentFix?.(threadId) ?? Promise.resolve())}>
              Ask the agent to fix
            </Button>
          ) : null}
        </div>
      ) : null}
    </>
  );
}

/** Side panel tab body for the thread's review/task gate (`t-gate` and `x-gate-*`). */
export function GatePanel({ threadId }: { threadId: string }) {
  const { gate, busyAction, actionError, runAction } = useThreadGate(threadId);
  const crewPreview = useCrewFlag();
  const projectId = useWorkspace((state) => state.threads[threadId]?.project_id ?? null);
  const projectIsGit = useWorkspace((s) => s.projects.data?.find((p) => p.id === projectId)?.is_git ?? true);
  const projectProfile = useCrewProfiles((state) => (projectId ? state.projects[projectId] : undefined));
  const global = useCrewProfiles((state) => state.global);
  const animated = global.botAnimations !== "off";
  const reviewerFaceStyle = resolveConfiguredFaceStyle(global, projectProfile, "reviewer");
  const hydrateProject = useCrewProfiles((state) => state.hydrateProject);

  useEffect(() => {
    if (!crewPreview || !projectId) return;
    const abort = new AbortController();
    void hydrateProject(projectId, abort.signal);
    return () => abort.abort();
  }, [crewPreview, projectId, hydrateProject]);

  const reviewerStale = crewPreview && projectProfile?.status === "stale";
  const staleMessage =
    projectProfile?.staleReasons && projectProfile.staleReasons.length > 0
      ? projectProfile.staleReasons.join(" · ")
      : "Reviewer model provider needs attention.";
  const openReviewerSetup = () =>
    navigate({ name: "crew", tab: "setup", ...(projectId ? { repo: projectId } : {}) });
  const client = gateApi();

  const certificate =
    projectId && projectIsGit ? (
      <SemReviewCertificate
        projectId={projectId}
        threadId={threadId}
        animated={animated}
        compact
        icon={<BotFace role="reviewer" faceStyle={reviewerFaceStyle} phaseSeed="reviewer" size={24} halo animated={animated} />}
        onJumpToCaller={(caller) => {
          void openThreadFileInCode(threadId, caller.file_path, {
            line: caller.start_line,
            endLine: caller.end_line ?? null,
            basis: "repository",
          });
        }}
      />
    ) : null;

  if (gate?.kind === "evidence") {
    const evidence = gate.evidence;
    return (
      <section className="gate-panel" aria-label="Review gate">
        <div className="gate-head"><strong role="status">{checkLabels[evidence.status]}</strong></div>
        <p className="gate-summary">{gate.unavailable ? "Couldn’t refresh checks for this attempt." : checkReasons[evidence.status]}</p>
        <div className="gate-kv-card gate-evidence">
          <span>Run <code>{gate.runId}</code></span>
          <span>Reviewed commit <code>{evidence.reviewed_commit ?? "Unknown"}</code></span>
          <span>Current commit <code>{evidence.current_commit ?? "Unknown"}</code></span>
        </div>
        <p className="gate-note">Automated checks only.</p>
        <div className="gate-actions">
          <Button small tone="quiet" onClick={notifyGateChanged}>Refresh checks</Button>
          {projectId && evidence.task_id && <Button small tone="quiet"
            onClick={() => navigate({ name: "crew", tab: "activity", repo: projectId, task: evidence.task_id! })}>View task</Button>}
        </div>
        {certificate}
      </section>
    );
  }

  if (!gate) {
    return (
      <>
        <Empty title={reviewerStale ? "Reviewer model needs attention" : "No review gate running"}>
          <BotFace role="reviewer" faceStyle={reviewerFaceStyle} phaseSeed="reviewer" state={reviewerStale ? "failed" : "idle"} size={28} halo animated={animated} />
          {reviewerStale ? <p className="gate-error-msg">{staleMessage}</p> : null}
          <div className="gate-actions">
            {reviewerStale ? (
              <Button small tone="primary" onClick={openReviewerSetup}>
                Fix Reviewer model
              </Button>
            ) : null}
            <Button small tone="quiet" onClick={() => navigate({ name: "pulls", tab: "gate" })}>
              Gate history
            </Button>
          </div>
        </Empty>
        {certificate}
      </>
    );
  }

  return (
    <section className="gate-panel" aria-label="Review gate">
      {actionError ? (
        <p className="field-error" role="alert">
          {actionError}
        </p>
      ) : null}

      {gate.kind === "running" ? (
        <>
          <div className="gate-head" role="status">
            <BotFace role="reviewer" faceStyle={reviewerFaceStyle} phaseSeed="reviewer" state="working" size={24} halo animated={animated} />
            <Loader2 size={14} className="spin" aria-hidden />
            <strong>{gate.title}</strong>
            {gate.elapsedLabel ? <span className="gate-elapsed">{gate.elapsedLabel}</span> : null}
          </div>
          <ul className="gate-steps" aria-label="Review steps">
            {gate.steps.map((step) => (
              <li key={step.id} className="gate-step" data-status={step.status}>
                <StepIcon status={step.status} />
                <span>{step.label}</span>
              </li>
            ))}
          </ul>
          <p className="gate-note">{gate.note ?? "The agent can’t commit until this passes or you choose Commit anyway."}</p>
          {gate.canCancel !== false ? (
            <div className="gate-actions">
              <Button tone="quiet" busy={busyAction === "cancel"} disabled={busyAction !== null} onClick={() => void runAction("cancel", () => client.cancel?.(threadId) ?? Promise.resolve())}>
                Cancel review
              </Button>
            </div>
          ) : null}
        </>
      ) : null}

      {gate.kind === "passed" ? (
        <>
          <div className="gate-head" role="status">
            <BotFace role="reviewer" faceStyle={reviewerFaceStyle} phaseSeed="reviewer" state="idle" size={24} halo animated={animated} />
            <Check size={14} aria-hidden />
            <strong>{gate.title}</strong>
            {gate.elapsedLabel ? <span className="gate-elapsed">{gate.elapsedLabel}</span> : null}
          </div>
          <p className="gate-summary">{gate.summary}</p>
          {gate.checks.length > 0 ? (
            <div className="gate-kv-card">
              {gate.checks.map((check) => (
                <div key={check.label} className="gate-kv">
                  <span>{check.label}</span>
                  <b>{check.result}</b>
                </div>
              ))}
            </div>
          ) : null}
          <div className="gate-actions">
            {gate.canCommit !== false ? (
              <Button tone="primary" busy={busyAction === "commit"} disabled={busyAction !== null} onClick={() => void runAction("commit", () => client.commit?.(threadId) ?? Promise.resolve())}>
                Commit
              </Button>
            ) : null}
            {gate.canSeeFull !== false ? (
              <Button tone="quiet" busy={busyAction === "seeFull"} disabled={busyAction !== null} onClick={() => void runAction("seeFull", () => client.seeFullReview?.(threadId) ?? Promise.resolve())}>
                See full review
              </Button>
            ) : null}
          </div>
        </>
      ) : null}

      {gate.kind === "selected" ? (
        <SelectedFindings threadId={threadId} gate={gate} busyAction={busyAction} animated={animated} reviewerFaceStyle={reviewerFaceStyle} runAction={runAction} />
      ) : null}

      {gate.kind === "error" ? (
        <>
          <div className="gate-error-head" role="alert">
            <BotFace role="reviewer" faceStyle={reviewerFaceStyle} phaseSeed="reviewer" state="failed" size={24} halo animated={animated} />
            <X size={14} aria-hidden />
            <span>{gate.title}</span>
            {gate.exitCode !== null && gate.exitCode !== undefined ? (
              <span className="gate-exit">exit code {gate.exitCode}</span>
            ) : null}
          </div>
          <p className="gate-error-msg">
            {gate.message?.trim() || (reviewerStale ? staleMessage : "Reviewer model failed to run this check.")}
          </p>
          <div className="gate-actions">
            {crewPreview ? (
              <Button tone="primary" disabled={busyAction !== null} onClick={openReviewerSetup}>
                Fix Reviewer model
              </Button>
            ) : null}
            {gate.canOpenProviders !== false ? (
              <Button tone={crewPreview ? "quiet" : "primary"} disabled={busyAction !== null} onClick={() => navigate({ name: "settings", section: "providers" })}>
                Open Providers
              </Button>
            ) : null}
            {gate.canRetry !== false ? (
              <Button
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
              <Button
                tone="quiet"
                busy={busyAction === "commitAnyway"}
                disabled={busyAction !== null}
                onClick={() => void runAction("commitAnyway", () => client.commitAnyway?.(threadId) ?? Promise.resolve())}
              >
                Commit anyway
              </Button>
            ) : null}
          </div>
          <p className="gate-note">{gate.note ?? "Commit anyway is recorded in the gate history."}</p>
        </>
      ) : null}

      {certificate}

      <div className="gate-panel-foot">
        <Button small tone="quiet" onClick={() => navigate({ name: "pulls", tab: "gate" })}>
          Gate history
        </Button>
      </div>
    </section>
  );
}
