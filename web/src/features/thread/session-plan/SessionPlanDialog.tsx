import { blockedHelp, dependencyLabel, dependents, ready } from "../../../lib/sessionPlanSteps";
import { canSendPersonKey } from "../../../api/personKey";
import { Check, Circle } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import type { SessionPlan } from "../../../generated/SessionPlan";
import type { SessionPlanState } from "../../../generated/SessionPlanState";
import { toFailure, useAsync } from "../../../lib/useAsync";
import type { PlanStepTarget } from "../../../product/state/planStep";
import { Button } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { readSessionPlan, updateSessionPlan } from "../api";
import { PlanCorrection, type CorrectionSource } from "../plan-review/PlanCorrection";
import { SessionSummary } from "../session/SessionSummary";
import { PlanProgressSummary } from "../plan/PlanProgressSummary";
import { PlanContinuations } from "../plan/PlanContinuations";
import { SessionPlanFork } from "./SessionPlanFork";
import { PlanMergeReview } from "../plan-review/PlanMergeReview";
import { PlanImport } from "../plan/PlanImport";
import { PlanAssignments, StepOwner, type StepOwnership } from "../plan/PlanAssignments";
import { planTitle } from "../plan/proposedPlan";
import { PlanExport, SessionPlanComparison, SessionPlanHistory } from "./SessionPlanComparison";
import { SessionDraftFiles } from "../session/SessionDraftFiles";
import { SessionPlanFields, StepCheckText, validPlan } from "./SessionPlanFields";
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
  const title = view === "merge" ? "Review combined draft" : view === "fork" ? "Review fork draft" : view === "history" ? "Compare revisions" : view === "conflict" ? "Plan changed" :
    detaching ? "Detach plan?" : editing ? plan ? "Revise plan" : "Attach plan" : "Session plan";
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
    {view === "summary" && <SessionSummary threadId={threadId} bots={bots} onClose={onNavigate} />}
    {notice && <p role="status">{notice}</p>}
    {view !== "history" && !conflict && <p className="sp-note">Current revision {current.revision}</p>}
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
      }} summary={(ownership) => plan ? <>
        <strong>{plan.title}</strong>
        {plan.steps.length > 0 && <Checklist key={current.revision} ownership={ownership} plan={plan} focusId={target?.revision === current.revision ? target.step_id : undefined} />}
        <details><summary>Read plan</summary>
          <div className="sp-source">{plan.markdown}</div>
          {plan.constraints && <div className="sp-source"><strong>Constraints</strong><br />{plan.constraints}</div>}
        </details>
        {proposal && current.revision === initial.revision &&
          <p className="sp-note">This session already has a plan. Detach it before attaching another proposal.</p>}
      </> : <p>No plan attached</p>} />
      {current.revision > 0 && <div className="sp-line">
        {current.revision > 1 && <Button onClick={() => show("history")}>Compare revisions</Button>}
        <PlanContinuations threadId={threadId} current={current} canWrite={canWrite} onNavigate={onNavigate} />
        {canWrite && plan && <Button small onClick={() => show("fork")}>Fork plan…</Button>}
        {canWrite && plan && <PlanExport key={current.revision} plan={plan} revision={current.revision} />}
      </div>}
      {canWrite ? <div className="sp-line">
        {plan && <Button tone="quiet" onClick={() => show("detach")}>Detach plan</Button>}
        <Button tone="primary" onClick={edit}>{plan ? "Revise plan" : "Attach plan"}</Button>
      </div> : <p className="sp-note">Open this session in the desktop app to attach, revise or detach a plan.</p>}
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

function Checklist({ plan, focusId, ownership }: { plan: SessionPlan; focusId?: string; ownership: StepOwnership }) {
  const next = ownership.status === "ready"
    ? plan.steps.find((step) => ready(plan.steps, step) && !ownership.active.some((row) => row.step_id === step.id))
    : plan.steps.find((step) => !step.completed);
  const complete = plan.steps.filter((step) => step.completed).length;
  return <>
    <div className="sp-line"><strong>Active plan</strong><span>{complete} of {plan.steps.length} complete</span></div>
    <progress className="sp-progress" aria-label="Completed steps" value={complete} max={plan.steps.length} />
    {next && <p className="sp-note">{ownership.status === "ready" ? "Next step" : "First open step"} · {next.title}</p>}
    <PlanProgressSummary steps={plan.steps} ownership={ownership} />
    <details open={!!focusId || plan.steps.length <= 6}><summary>Checklist</summary>
    {plan.steps.map((step) => {
      const Icon = step.completed ? Check : Circle;
      const focus = step.id === focusId;
      return <div key={step.id} className="sp-step sp-saved-step" data-dialog-focus={focus || undefined} tabIndex={focus ? -1 : undefined}>
        <Icon size={14} aria-label={step.completed ? "Complete" : "Open"} /><div>{step.title}
          {!!step.depends_on?.length && <small className="sp-note">{dependencyLabel(plan.steps, step)}</small>}
          <details className="sp-step-details">
            <summary aria-label={`Step details for ${step.title}`}>Step details</summary>
            <div>
              <StepOwner ownership={ownership} stepId={step.id} />
              <StepRelations title="Prerequisites" steps={plan.steps.filter((other) => step.depends_on?.includes(other.id))} />
              <StepRelations title="Dependent steps" steps={dependents(plan.steps, step.id)} />
              <StepCheckText step={step} />
              {step.evidence?.trim() && <p className="sp-note">Private to this session and its draft files. A note doesn’t prove verification.</p>}
            </div>
          </details>
        </div></div>;
    })}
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
