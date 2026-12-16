import { Check, ChevronRight, Circle, GitBranch } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { canSendPersonKey } from "../../../api/personKey";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import type { SessionPlan } from "../../../generated/SessionPlan";
import type { SessionPlanState } from "../../../generated/SessionPlanState";
import { blockedHelp, dependencyLabel, dependents, ready } from "../../../lib/sessionPlanSteps";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { runStateLabels } from "../../../product/runs/stateLabels";
import { useConnectionKind } from "../../../product/state/connection";
import type { PlanStepTarget } from "../../../product/state/planStep";
import { useWorkspace } from "../../../product/state/workspace";
import { Button } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { BotFace, DEFAULT_BOT_FACE_STYLE } from "../../crew";
import { readSessionPlan, updateSessionPlan } from "../api";
import { botFaceRoleOf, botFaceStateOf } from "../crew/botMapping";
import { PlanCorrection, type CorrectionSource } from "../plan-review/PlanCorrection";
import { PlanMergeReview } from "../plan-review/PlanMergeReview";
import { PlanAssignments, StepOwner, type StepOwnership } from "../plan/PlanAssignments";
import { PlanContinuations } from "../plan/PlanContinuations";
import { PlanImport } from "../plan/PlanImport";
import { PlanProgressSummary } from "../plan/PlanProgressSummary";
import { planTitle } from "../plan/proposedPlan";
import { SessionCheckpoint } from "../session/SessionCheckpoint";
import { SessionDraftFiles } from "../session/SessionDraftFiles";
import { SessionSummary } from "../session/SessionSummary";
import { PlanExport, SessionPlanComparison, SessionPlanHistory } from "./SessionPlanComparison";
import { SessionPlanFields, StepCheckText, validPlan } from "./SessionPlanFields";
import { SessionPlanFork } from "./SessionPlanFork";
import "./sessionPlan.css";

interface Props {
  threadId: string;
  proposal?: string;
  correction?: CorrectionSource;
  target?: PlanStepTarget;
  bots?: readonly DelegatedBotSummary[];
  onClose(): void;
  onNavigate?(): void;
}

export function SessionPlanDialog({ threadId, proposal, correction, target, bots, onClose, onNavigate }: Props) {
  const read = useAsync(`session-plan:${threadId}`, (signal) => readSessionPlan(threadId, signal), {
    refreshOn: (what) => what === `session_plan:${threadId}`,
  });
  const admittedTarget = useRef<string | null>(null);
  if (read.status !== "ready") {
    return <Dialog title="Session plan" onClose={onClose}>
      {read.status === "error"
        ? <p role="alert">{read.error.message} <Button onClick={read.reload}>Retry</Button></p>
        : <p role="status">Reading session plan…</p>}
    </Dialog>;
  }
  const targetKey = target ? `${threadId}:${target.thread_id}:${target.plan_id}:${target.revision}:${target.step_id}` : null;
  if (target && admittedTarget.current !== targetKey) {
    if (target.thread_id !== threadId || target.plan_id !== read.data.plan?.id ||
        target.revision !== read.data.revision || !read.data.plan.steps.some((step) => step.id === target.step_id)) {
      return <Dialog title="Session plan" onClose={onClose}>
        <p role="alert">This step changed or is no longer available. Search again.</p>
      </Dialog>;
    }
    admittedTarget.current = targetKey;
  }
  return <PlanView correction={correction} target={target} key={threadId} threadId={threadId} initial={read.data} onNavigate={onNavigate} bots={bots} proposal={proposal} onClose={onClose} />;
}

function blankPlan(proposal = ""): SessionPlan {
  return { id: "", title: planTitle(proposal) ?? "", markdown: proposal, constraints: "", steps: [] };
}

type View = "correction" | "fork" | "summary" | "edit" | "detach" | "history" | "conflict" | "merge";

function PlanView({ threadId, initial, target, proposal, correction, bots, onClose, onNavigate = onClose }: Props & { initial: SessionPlanState }) {
  const canWrite = canSendPersonKey();
  const thread = useWorkspace((state) => state.threads[threadId]);
  const connection = useConnectionKind();
  const [current, setCurrent] = useState(initial);
  const [view, setView] = useState<View>(correction ? "correction" : canWrite && proposal && !initial.plan ? "edit" : "summary");
  const [draft, setDraft] = useState(() => initial.plan ?? blankPlan(proposal));
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState("");
  const [attempt, setAttempt] = useState<SessionPlan | null>(null);
  const writing = useRef(false);
  useEffect(() => {
    if (view === "summary" && initial.revision > current.revision) {
      setCurrent(initial);
    }
  }, [initial, current.revision, view]);
  const plan = current.plan;
  const editing = view === "edit";
  const detaching = view === "detach";
  const conflict = view === "conflict" || view === "merge";
  const runState = thread ? (thread.active_run?.state ?? thread.last_run_state) : undefined;
  const title = view === "merge" ? "Review combined draft" : view === "fork" ? "Review fork draft" : view === "history" ? "Compare revisions" : view === "conflict" ? "Plan changed" :
    detaching ? "Detach plan?" : editing ? plan ? "Revise plan" : "Attach plan" : (thread?.title || "Session plan");
  const show = (next: View) => {
    setError("");
    setNotice("");
    setView(next);
  };
  const edit = () => {
    setDraft(plan ?? blankPlan(proposal));
    show("edit");
  };
  const save = async () => {
    if (writing.current || !canWrite || (correction && !correction.current())) return;
    writing.current = true;
    setBusy(true);
    setError("");
    const next = detaching ? null : draft;
    try {
      const saved = await updateSessionPlan(threadId, { expected_revision: current.revision, plan: next });
      setCurrent(saved);
      show("summary");
      setNotice(saved.plan ? `Revision ${saved.revision} saved` : "Plan detached");
    } catch (cause) {
      const failure = toFailure(cause);
      if (failure.status === 409 && failure.code === "session_plan_conflict") {
        setAttempt(next);
        show("conflict");
      } else if (failure.code === "desktop_required" || failure.code === "person_required") {
        setError("Open this session in the desktop app to change its plan. Nothing was saved.");
      } else setError(failure.message);
    } finally {
      writing.current = false;
      setBusy(false);
    }
  };
  const close = () => {
    if (view === "summary" || (correction && editing)) onClose();
    else if (view === "merge") show("conflict");
    else if (view === "conflict") show(attempt ? "edit" : "detach");
    else show("summary");
  };
  if (view === "correction" && correction) {
    return <PlanCorrection current={current} message={correction.text} onClose={onClose} onReview={(next) => {
      if (!canWrite || !correction.current()) return;
      setDraft(next);
      show("edit");
    }} />;
  }
  const footer = editing || detaching ? <>
    <Button disabled={busy} data-dialog-focus={detaching || undefined} onClick={close}>Cancel</Button>
    <Button tone={detaching ? "danger" : "primary"} busy={busy} disabled={editing && !validPlan(draft, plan?.steps)} onClick={() => void save()}>
      {detaching ? "Detach plan" : plan ? "Save revision" : "Use as session plan"}
    </Button>
  </> : undefined;
  return <Dialog title={title} onClose={close} busy={busy} className="session-plan" footer={footer}>
    {view === "summary" && (
      <div className="sp-meta-row" aria-label="Session metadata">
        {(thread?.engine || thread?.model) && (
          <span className="sp-badge">{[thread.engine, thread.model].filter(Boolean).join(" · ")}</span>
        )}
        {thread?.worktree?.branch && (
          <span className="sp-badge">
            <GitBranch size={12} aria-hidden="true" />
            <span className="sp-mono">{thread.worktree.branch}</span>
          </span>
        )}
        {plan && current.revision > 0 ? (
          <span className="sp-pill sp-pill-done">
            <Check size={11} aria-hidden="true" />
            Rev {current.revision} · Auto-synced
          </span>
        ) : (
          <span className="sp-badge">Rev {current.revision}</span>
        )}
        {runState && <span className="sp-badge">{runStateLabels[runState]}</span>}
        {connection && <span className="sp-badge">Last known status</span>}
        <span className="sp-sr-only">Current revision {current.revision}</span>
      </div>
    )}
    {notice && <p role="status">{notice}</p>}
    {view !== "summary" && view !== "history" && !conflict && <p className="sp-note">Current revision {current.revision}</p>}
    {editing && <fieldset className="sp-stack" disabled={busy}>
      <p className="sp-note">Future Solo turns in this thread use the saved plan as context. Saving starts no work.</p>
      <PlanImport draft={draft} pinned={plan?.markdown} onChange={setDraft} />
      <SessionDraftFiles threadId={threadId} current={current} draft={draft} onChange={setDraft} />
      <SessionPlanFields plan={draft} previous={plan?.steps} onChange={setDraft} />
    </fieldset>}
    {detaching && plan && <>
      <PlanAssignments threadId={threadId} current={current} canWrite={canWrite} detaching onNavigate={onNavigate} onLatest={setCurrent} />
      <strong>{plan.title}</strong>
      <p>This removes the plan from this session. Previous revisions stay in history. Running work continues.</p>
    </>}
    {view === "summary" && <>
      <PlanAssignments threadId={threadId} current={current} canWrite={canWrite} onNavigate={onNavigate} onLatest={(latest) => {
        setNotice("");
        setCurrent((before) => latest.revision > before.revision ? latest : before);
      }} summary={(ownership) => plan ? <div className="sp-plan-section">
        <strong className="sp-plan-title">{plan.title}</strong>
        {plan.steps.length > 0 && <Checklist key={current.revision} ownership={ownership} plan={plan} bots={bots} focusId={target?.revision === current.revision ? target.step_id : undefined} />}
        <details className="sp-disc">
          <summary className="sp-disc-hd">
            <ChevronRight size={14} className="sp-disc-chev" aria-hidden="true" />
            <span>Read plan</span>
          </summary>
          <div className="sp-disc-body">
            <div className="sp-source">{plan.markdown}</div>
            {plan.constraints && <div className="sp-source"><strong>Constraints</strong><br />{plan.constraints}</div>}
          </div>
        </details>
        {proposal && current.revision === initial.revision &&
          <p className="sp-note">This session already has a plan. Detach it before attaching another proposal.</p>}
      </div> : <div className="sp-empty">
        <strong>No plan attached</strong>
        <p className="sp-note">Chief of Staff attaches a session plan automatically when planning or delegating. You can also attach one manually.</p>
        {canWrite ? <Button onClick={edit}>Attach plan</Button>
          : <p className="sp-note">Open this session in the desktop app to attach, revise or detach a plan.</p>}
      </div>} />
      {current.revision > 0 && <div className="sp-line">
        {current.revision > 1 && <Button onClick={() => show("history")}>Compare revisions</Button>}
        <PlanContinuations threadId={threadId} current={current} canWrite={canWrite} onNavigate={onNavigate} />
        {canWrite && plan && <Button small onClick={() => show("fork")}>Fork plan…</Button>}
        {canWrite && plan && <PlanExport key={current.revision} plan={plan} revision={current.revision} />}
      </div>}
      {plan && (canWrite ? <div className="sp-line">
        <Button tone="quiet" onClick={() => show("detach")}>Detach plan</Button>
        <Button tone="primary" onClick={edit}>Revise plan</Button>
      </div> : <p className="sp-note">Open this session in the desktop app to attach, revise or detach a plan.</p>)}
      <SessionSummary threadId={threadId} bots={bots} onClose={onNavigate} showHeader={false} showCheckpoint={false} />
      {thread && <SessionCheckpoint threadId={threadId} />}
    </>}
    {view === "fork" && canWrite && plan && <SessionPlanFork threadId={threadId} plan={plan} revision={current.revision} onCancel={close} />}
    {view === "history" && <>
      <SessionPlanHistory threadId={threadId} current={current} onRestore={canWrite ? (snapshot, revision) => {
        setDraft(snapshot);
        show("edit");
        setNotice(`Draft from revision ${revision}. Nothing has been saved.`);
      } : undefined} />
      <div><Button onClick={close}>Back to plan</Button></div>
    </>}
    {conflict && <Conflict threadId={threadId} attempt={attempt} revision={current.revision} onCancel={close}
      base={canWrite ? plan : null} reviewing={view === "merge"} onReview={() => show("merge")}
      onCombined={(latest, combined) => {
        setCurrent(latest);
        setDraft(combined);
        show("edit");
        setNotice("Review the combined draft before saving a new revision.");
      }}
      onUseLatest={(latest) => {
        setCurrent(latest);
        show("summary");
      }} />}
    {error && <p role="alert" className="field-error">{error}</p>}
  </Dialog>;
}

function Checklist({
  plan,
  focusId,
  ownership,
  bots,
}: {
  plan: SessionPlan;
  focusId?: string;
  ownership: StepOwnership;
  bots?: readonly DelegatedBotSummary[];
}) {
  const next = ownership.status === "ready"
    ? plan.steps.find((step) => ready(plan.steps, step) && !ownership.active.some((row) => row.step_id === step.id))
    : plan.steps.find((step) => !step.completed);
  const complete = plan.steps.filter((step) => step.completed).length;
  const pct = plan.steps.length ? Math.round((complete / plan.steps.length) * 100) : 0;
  return <>
    <div className="sp-prog-box">
      <div className="sp-prog-hd">
        <span>Session plan checklist</span>
        <span className="sp-prog-stats">
          <b className="sp-prog-count">{complete} of {plan.steps.length} complete</b>
          <span className="sp-prog-pct" aria-hidden="true">· {pct}%</span>
        </span>
      </div>
      <progress
        className="sp-progress"
        data-complete={complete === plan.steps.length ? "true" : undefined}
        aria-label="Completed steps"
        value={complete}
        max={plan.steps.length}
      />
    </div>
    {next && <p className="sp-note">{ownership.status === "ready" ? "Next step" : "First open step"} · {next.title}</p>}
    <PlanProgressSummary steps={plan.steps} ownership={ownership} />
    <details className="sp-disc" open={!!focusId || plan.steps.length <= 6}>
      <summary className="sp-disc-hd">
        <ChevronRight size={14} className="sp-disc-chev" aria-hidden="true" />
        <span>Checklist</span>
        <span className="sp-cnt">{plan.steps.length}</span>
      </summary>
      <div className="sp-steps">
        {plan.steps.map((step) => {
          const assignment = ownership.status === "ready"
            ? ownership.active.find((row) => row.step_id === step.id)
            : undefined;
          const ownerBot = assignment
            ? (bots ?? []).find((bot) => bot.active_task_id === assignment.task_id)
            : undefined;
          const blocked = !step.completed && !ready(plan.steps, step);
          const working = !step.completed && Boolean(assignment);
          const focus = step.id === focusId;
          return <div key={step.id} className="sp-step sp-saved-step" data-dialog-focus={focus || undefined} tabIndex={focus ? -1 : undefined}>
            <span className={`sp-step-ic ${step.completed ? "sp-step-ic-done" : working ? "sp-step-ic-work" : ""}`}>
              {step.completed
                ? <Check size={11} aria-label="Complete" />
                : working
                  ? <span className="sp-dot" aria-hidden="true" />
                  : <Circle size={11} aria-label="Open" />}
            </span>
            <div>
              <div className="sp-step-row">
                <span className={`sp-step-title ${blocked ? "sp-step-title-muted" : ""}`}>{step.title}</span>
                <span className="sp-step-badges">
                  {ownerBot ? (
                    <span className="sp-badge">
                      <BotFace
                        role={botFaceRoleOf(ownerBot.role, ownerBot.bot_id)}
                        faceStyle={ownerBot.face_style ?? DEFAULT_BOT_FACE_STYLE}
                        state={botFaceStateOf(ownerBot)}
                        size={16}
                        halo={false}
                        animated={false}
                        phaseSeed={ownerBot.bot_id}
                      />
                      {ownerBot.bot_name}
                    </span>
                  ) : assignment ? (
                    <span className="sp-badge">Crew</span>
                  ) : null}
                  {step.completed ? (
                    <span className="sp-pill sp-pill-done">Done</span>
                  ) : working ? (
                    <span className="sp-pill sp-pill-work">Working</span>
                  ) : blocked ? (
                    <span className="sp-pill sp-pill-wait">Waiting</span>
                  ) : null}
                </span>
              </div>
              {!!step.depends_on?.length && <small className="sp-note">{dependencyLabel(plan.steps, step)}</small>}
              <details className="sp-step-details">
                <summary aria-label={`Step details for ${step.title}`}>
                  <ChevronRight size={14} className="sp-disc-chev" aria-hidden="true" />
                  Step details
                </summary>
                <div>
                  <StepOwner ownership={ownership} stepId={step.id} />
                  <StepRelations title="Prerequisites" steps={plan.steps.filter((other) => step.depends_on?.includes(other.id))} />
                  <StepRelations title="Dependent steps" steps={dependents(plan.steps, step.id)} />
                  <StepCheckText step={step} />
                  {step.evidence?.trim() && <p className="sp-note">Private to this session and its draft files. A note doesn’t prove verification.</p>}
                </div>
              </details>
            </div>
          </div>;
        })}
      </div>
    </details>
    {plan.steps.some((step) => !step.completed && !ready(plan.steps, step)) && <p className="sp-note">{blockedHelp}</p>}
  </>;
}

function StepRelations({ title, steps }: { title: string; steps: SessionPlan["steps"] }) {
  return <div>
    <strong>{title}</strong>
    {steps.length ? <ul aria-label={title}>
      {steps.map((step) => <li key={step.id}>{step.title} · {step.completed ? "Complete" : "Open"}</li>)}
    </ul> : <div className="sp-note">None</div>}
  </div>;
}

/** A conflict can be compared or cancelled. Only explicitly choosing latest discards the draft. */
function Conflict({ threadId, attempt, revision, onCancel, onUseLatest, base, reviewing, onReview, onCombined }: {
  base: SessionPlan | null; reviewing: boolean; onReview(): void; onCombined(latest: SessionPlanState, plan: SessionPlan): void;
  threadId: string; attempt: SessionPlan | null; revision: number; onCancel(): void; onUseLatest(latest: SessionPlanState): void;
}) {
  const read = useAsync(`plan-conflict:${threadId}:${revision}`, (signal) => readSessionPlan(threadId, signal));
  const [compare, setCompare] = useState(false);
  const review = useRef<HTMLButtonElement>(null);
  const wasReviewing = useRef(false);
  useLayoutEffect(() => {
    if (!reviewing && wasReviewing.current) review.current?.focus();
    wasReviewing.current = reviewing;
  }, [reviewing]);
  const latest = read.status === "ready" ? read.data : null;
  const latestPlan = latest?.plan;
  const compatible = base?.id.trim() && attempt?.id === base.id && latest && latestPlan?.id === base.id && latest.revision > revision;
  if (reviewing && compatible && base && attempt && latest && latestPlan) {
    return <PlanMergeReview base={base} draft={attempt} latest={latestPlan} revision={latest.revision}
      onBack={onCancel} onUse={(combined) => onCombined(latest, combined)} />;
  }
  return <>
    <p role="alert">The plan changed since revision {revision}. Nothing was saved.</p>
    {read.status === "error" && <p>{read.error.message} <Button onClick={read.reload}>Retry</Button></p>}
    {read.status === "loading" && <p role="status">Reading session plan…</p>}
    {read.status === "ready" && <>
      <p>Revision {read.data.revision} is available. Using it discards {attempt ? "your draft" : "the pending detach request"}.</p>
      {compare ? <SessionPlanComparison left={attempt} right={read.data.plan} leftLabel={attempt ? "Your draft" : "Detach request"} rightLabel={`Revision ${read.data.revision}`} />
        : <div><Button onClick={() => setCompare(true)}>Compare revisions</Button></div>}
    </>}
    <div className="sp-line">
      <Button onClick={onCancel}>Cancel</Button>
      {compatible && <Button ref={review} onClick={onReview}>Review combined draft</Button>}
      {read.status === "ready" && <Button tone="primary" onClick={() => onUseLatest(read.data)}>Use latest revision</Button>}
    </div>
  </>;
}
