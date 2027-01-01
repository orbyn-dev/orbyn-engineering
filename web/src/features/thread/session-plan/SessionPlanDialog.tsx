import { Check, ChevronRight, Circle, GitBranch } from "lucide-react";
import "../../../styles/thread-overlays.css";
import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { canSendPersonKey } from "../../../api/personKey";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import type { SessionPlan } from "../../../generated/SessionPlan";
import type { SessionPlanState } from "../../../generated/SessionPlanState";
import { blockedHelp, dependencyLabel, dependents, ready } from "../../../lib/sessionPlanSteps";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useConnectionKind } from "../../../product/state/connection";
import { planWriteBlockReason, type PlanStepTarget } from "../../../product/state/planStep";
import { useWorkspace } from "../../../product/state/workspace";
import { Button } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { tabbables } from "../../../ui/focusReturn";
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
import { useDialogFocusReveal } from "./useDialogFocusReveal";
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

function shouldManageFocus(dialog: HTMLElement | null): boolean {
  if (!dialog) return false;
  const active = document.activeElement;
  return !active || active === document.body || active === document.documentElement || active === dialog || dialog.contains(active);
}

function focusViewTarget(dialog: HTMLElement | null): HTMLElement | null {
  if (!dialog) return null;
  const preferred = dialog.querySelector<HTMLElement>("[data-dialog-focus], [autofocus]");
  if (preferred && !preferred.matches(":disabled")) {
    preferred.focus();
    return preferred;
  }
  const body = dialog.querySelector<HTMLElement>(".dialog-body");
  const target = (body ? tabbables(body)[0] : undefined) ?? tabbables(dialog)[0] ?? null;
  target?.focus();
  return target;
}

function focusableButton(button: HTMLButtonElement | null): button is HTMLButtonElement {
  return Boolean(button && button.isConnected && !button.disabled && !button.closest("[inert], [hidden]"));
}

function focusSummaryButton(dialog: HTMLElement | null, primary: HTMLButtonElement | null, fallback: HTMLButtonElement | null): HTMLElement | null {
  const button = focusableButton(primary) ? primary : focusableButton(fallback) ? fallback : null;
  if (button) {
    button.focus();
    return button;
  }
  return focusViewTarget(dialog);
}

export function SessionPlanDialog({ threadId, proposal, correction, target, bots, onClose, onNavigate }: Props) {
  const read = useAsync(`session-plan:${threadId}`, (signal) => readSessionPlan(threadId, signal), {
    refreshOn: (what) => what === `session_plan:${threadId}`,
  });
  const dialogId = useId();
  const admittedTarget = useRef<string | null>(null);
  const openerRef = useRef<HTMLElement | null>(null);
  const capturedOpener = useRef(false);
  if (!capturedOpener.current) {
    capturedOpener.current = true;
    const active = typeof document !== "undefined" ? document.activeElement : null;
    openerRef.current = active instanceof HTMLElement && active !== document.body && active !== document.documentElement
      ? active
      : null;
  }
  const mounted = useRef(false);
  useLayoutEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      const dialog = document.getElementById(dialogId);
      const active = document.activeElement;
      const shouldRestore = !active || active === document.body || active === document.documentElement
        || (dialog !== null && (active === dialog || dialog.contains(active)));
      if (!shouldRestore) return;
      queueMicrotask(() => {
        queueMicrotask(() => {
          if (mounted.current) return;
          const opener = openerRef.current;
          if (!opener || !opener.isConnected || opener.closest("[inert], [hidden]")) return;
          const style = getComputedStyle(opener);
          if (style.display === "none" || style.visibility === "hidden") return;
          const now = document.activeElement;
          const pageTitle = document.querySelector<HTMLElement>("[data-page-title]");
          if (now && now !== document.body && now !== document.documentElement && now !== pageTitle) return;
          opener.focus();
        });
      });
    };
  }, [dialogId]);
  const prevReadStatus = useRef(read.status);
  useLayoutEffect(() => {
    const previous = prevReadStatus.current;
    prevReadStatus.current = read.status;
    if (previous === read.status || read.status === "ready") return;
    const dialog = document.getElementById(dialogId);
    if (!shouldManageFocus(dialog)) return;
    const active = document.activeElement;
    if (!active || active === document.body || active === document.documentElement || active === dialog) {
      focusViewTarget(dialog);
    }
  }, [read.status, dialogId]);
  if (read.status !== "ready" && !read.data) {
    return <Dialog id={dialogId} title="Session plan" onClose={onClose}>
      {read.status === "error"
        ? <p role="alert">{read.error.message} <Button onClick={read.reload}>Retry</Button></p>
        : <p role="status">Reading session plan…</p>}
    </Dialog>;
  }
  const initialPlan = read.data!;
  const targetKey = target ? `${threadId}:${target.thread_id}:${target.plan_id}:${target.revision}:${target.step_id}` : null;
  if (target && admittedTarget.current !== targetKey) {
    if (target.thread_id !== threadId || target.plan_id !== initialPlan.plan?.id ||
        target.revision !== initialPlan.revision || !initialPlan.plan.steps.some((step) => step.id === target.step_id)) {
      return <Dialog id={dialogId} title="Session plan" onClose={onClose}>
        <p role="alert">This step changed or is no longer available. Search again.</p>
      </Dialog>;
    }
    admittedTarget.current = targetKey;
  }
  return <PlanView dialogId={dialogId} correction={correction} target={target} key={threadId} threadId={threadId} initial={initialPlan} onNavigate={onNavigate} bots={bots} proposal={proposal} onClose={onClose} />;
}

function blankPlan(proposal = ""): SessionPlan {
  return { id: "", title: planTitle(proposal) ?? "", markdown: proposal, constraints: "", steps: [] };
}

type View = "correction" | "fork" | "summary" | "edit" | "detach" | "history" | "conflict" | "merge";
type SummaryTrigger = "history" | "fork" | "detach" | "edit";

function PlanView({ dialogId, threadId, initial, target, proposal, correction, bots, onClose, onNavigate = onClose }: Props & { dialogId: string; initial: SessionPlanState }) {
  const canWrite = canSendPersonKey();
  const thread = useWorkspace((state) => state.threads[threadId]);
  const connection = useConnectionKind();
  const [current, setCurrent] = useState(initial);
  const [handoffOpen, setHandoffOpen] = useState(false);
  const [restoreHandoffFocus, setRestoreHandoffFocus] = useState(false);
  const [view, setView] = useState<View>(correction ? "correction" : canWrite && proposal && !initial.plan ? "edit" : "summary");
  const [draft, setDraft] = useState(() => initial.plan ?? blankPlan(proposal));
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState("");
  const [attempt, setAttempt] = useState<SessionPlan | null>(null);
  const writing = useRef(false);
  const prevView = useRef<View | null>(null);
  const wasHandoffOpen = useRef(false);
  const returnTrigger = useRef<SummaryTrigger | null>(null);
  const compareTriggerRef = useRef<HTMLButtonElement>(null);
  const forkTriggerRef = useRef<HTMLButtonElement>(null);
  const detachTriggerRef = useRef<HTMLButtonElement>(null);
  const editTriggerRef = useRef<HTMLButtonElement>(null);
  const focusReveal = useDialogFocusReveal(dialogId, view === "summary");
  useEffect(() => {
    const wasOpen = wasHandoffOpen.current;
    wasHandoffOpen.current = handoffOpen;
    // A new revision remounts the assignments list. Keep the draft and its
    // original reference until the person closes or finishes the handoff.
    if (view === "summary" && !handoffOpen && initial.revision > current.revision) {
      const dialog = document.getElementById(dialogId);
      const active = document.activeElement;
      const focusInHandoff = Boolean(
        dialog && active instanceof Element && dialog.contains(active) && active.closest("[data-plan-handoff]"),
      );
      if ((wasOpen && shouldManageFocus(dialog)) || focusInHandoff) {
        setRestoreHandoffFocus(true);
      }
      setCurrent(initial);
    }
  }, [initial, current.revision, view, handoffOpen, dialogId]);
  const writeBlocked = useWorkspace((state) => Boolean(planWriteBlockReason(threadId, target, state, connection)));
  useEffect(() => { if (!writeBlocked) setError((prev) => prev.endsWith("before saving.") ? "" : prev); }, [writeBlocked]);
  useEffect(() => {
    if (!restoreHandoffFocus) return;
    const cancelOnDeliberateMove = (event: FocusEvent) => {
      const targetNode = event.target;
      if (targetNode instanceof HTMLElement && targetNode.tagName !== "DIALOG") {
        setRestoreHandoffFocus(false);
      }
    };
    document.addEventListener("focusin", cancelOnDeliberateMove, true);
    return () => document.removeEventListener("focusin", cancelOnDeliberateMove, true);
  }, [restoreHandoffFocus]);
  const handleHandoffFocusRestored = useCallback((outcome: "restored" | "unavailable") => {
    setRestoreHandoffFocus(false);
    if (outcome !== "unavailable") return;
    const dialog = document.getElementById(dialogId);
    if (!shouldManageFocus(dialog)) return;
    const active = document.activeElement;
    if (active && active !== document.body && active !== document.documentElement && active !== dialog) return;
    const focusedTarget = focusSummaryButton(dialog, compareTriggerRef.current, editTriggerRef.current);
    if (focusedTarget) focusReveal.track(focusedTarget);
  }, [dialogId, focusReveal]);
  useLayoutEffect(() => {
    const previous = prevView.current;
    prevView.current = view;
    if (view !== "summary") focusReveal.clear();
    if (previous === null || previous === view || view === "correction" || view === "merge") return;
    if (previous === "merge" && view === "conflict") return;
    const dialog = document.getElementById(dialogId);
    if (!shouldManageFocus(dialog)) return;
    if (view === "summary") {
      const trigger = returnTrigger.current;
      returnTrigger.current = null;
      const targetButton = trigger === "history" ? compareTriggerRef.current
        : trigger === "fork" ? forkTriggerRef.current
        : trigger === "detach" ? detachTriggerRef.current
        : trigger === "edit" ? editTriggerRef.current
        : null;
      const focusedTarget = focusSummaryButton(dialog, targetButton, editTriggerRef.current);
      if (focusedTarget) focusReveal.track(focusedTarget);
      return;
    }
    focusViewTarget(dialog);
  }, [view, dialogId, focusReveal]);
  const handleSubviewStatus = useCallback(() => {
    const dialog = document.getElementById(dialogId);
    if (!shouldManageFocus(dialog)) return;
    const active = document.activeElement;
    const body = dialog?.querySelector<HTMLElement>(".dialog-body") ?? null;
    if (!active || active === document.body || active === document.documentElement || active === dialog || body?.contains(active)) {
      focusViewTarget(dialog);
    }
  }, [dialogId]);
  const plan = current.plan;
  const editing = view === "edit";
  const detaching = view === "detach";
  const conflict = view === "conflict" || view === "merge";
  const title = view === "merge" ? "Review combined draft" : view === "fork" ? "Review fork draft" : view === "history" ? "Compare revisions" : view === "conflict" ? "Plan changed" :
    detaching ? "Detach plan?" : editing ? plan ? "Revise plan" : "Attach plan" : (thread?.title || "Session plan");
  const show = (next: View) => {
    if (next !== "summary") focusReveal.clear();
    setError("");
    setNotice("");
    setView(next);
  };
  const openFromSummary = (next: SummaryTrigger) => {
    returnTrigger.current = next;
    if (next === "edit") {
      setDraft(plan ?? blankPlan(proposal));
    }
    show(next);
  };
  const correctionUnavailable = Boolean(correction && (connection || correction.unavailable));
  const save = async () => {
    if (writing.current || !canWrite || correctionUnavailable || (correction && !correction.current())) return;
    const blocked = planWriteBlockReason(threadId, target);
    if (blocked) { setError(blocked); return; }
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
      if (!canWrite || !(correction.canReview ?? correction.current)()) return;
      setDraft(next);
      show("edit");
    }} />;
  }
  const footer = editing || detaching ? <>
    <Button disabled={busy} data-dialog-focus={detaching || undefined} onClick={close}>Cancel</Button>
    <Button tone={detaching ? "danger" : "primary"} busy={busy} disabled={correctionUnavailable || (editing && !validPlan(draft, plan?.steps))} onClick={() => void save()}>
      {detaching ? "Detach plan" : plan ? "Save revision" : "Use as session plan"}
    </Button>
  </> : undefined;
  const subtitle = view !== "summary" && view !== "history" && !conflict
    ? <p className="sp-note">Current revision {current.revision}</p>
    : undefined;
  return <Dialog id={dialogId} title={title} subtitle={subtitle} onClose={close} busy={busy} className="session-plan" footer={footer}>
    {view === "summary" && (
      <div className="sp-meta-row" aria-label="Session metadata">
        {thread?.worktree?.branch && (
          <span className="sp-badge">
            <GitBranch size={12} aria-hidden="true" />
            <span className="sp-mono">{thread.worktree.branch}</span>
          </span>
        )}
        {plan && current.revision > 0 ? (
          <span className="sp-pill sp-pill-done">
            <Check size={11} aria-hidden="true" />
            Rev {current.revision}
          </span>
        ) : (
          <span className="sp-badge">Rev {current.revision}</span>
        )}
        {connection && <span className="sp-badge">Last known status</span>}
        <span className="sp-sr-only">Current revision {current.revision}</span>
      </div>
    )}
    {notice && <p role="status">{notice}</p>}
    {editing && <fieldset className="sp-stack" disabled={busy}>
      <p className="sp-note">Saved plans guide future turns without starting work.</p>
      <PlanImport draft={draft} pinned={plan?.markdown} onChange={setDraft} />
      <SessionDraftFiles threadId={threadId} current={current} draft={draft} onChange={setDraft} />
      <SessionPlanFields plan={draft} previous={plan?.steps} onChange={setDraft} />
    </fieldset>}
    {detaching && plan && <>
      <PlanAssignments threadId={threadId} current={current} canWrite={canWrite} detaching onNavigate={onNavigate} onLatest={setCurrent} />
      <strong>{plan.title}</strong>
      <p>Removes the plan from this session while keeping history and active work.</p>
    </>}
    {view === "summary" && <>
      <PlanAssignments threadId={threadId} current={current} canWrite={canWrite} onHandoffChange={setHandoffOpen} restoreHandoffFocus={restoreHandoffFocus} onHandoffFocusRestored={handleHandoffFocusRestored} onNavigate={onNavigate} onLatest={(latest) => {
        setNotice("");
        if (latest.revision > current.revision && shouldManageFocus(document.getElementById(dialogId))) {
          setRestoreHandoffFocus(true);
        }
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
          <p className="sp-note">Detach the current plan before attaching another.</p>}
      </div> : <div className="sp-empty">
        <strong>No plan attached</strong>
        <p className="sp-note">Attach a plan manually, or let Chief of Staff create one.</p>
        {canWrite ? <Button ref={editTriggerRef} onClick={() => openFromSummary("edit")}>Attach plan</Button>
          : <p className="sp-note">Open this session in the desktop app to attach, revise or detach a plan.</p>}
      </div>} />
      {current.revision > 0 && <div className="sp-line">
        {current.revision > 1 && <Button ref={compareTriggerRef} onClick={() => openFromSummary("history")}>Compare revisions</Button>}
        <PlanContinuations threadId={threadId} current={current} canWrite={canWrite} onNavigate={onNavigate} />
        {canWrite && plan && <Button ref={forkTriggerRef} small onClick={() => openFromSummary("fork")}>Fork plan…</Button>}
        {canWrite && plan && <PlanExport key={current.revision} plan={plan} revision={current.revision} />}
      </div>}
      {plan && (canWrite ? <div className="sp-line">
        <Button ref={detachTriggerRef} tone="quiet" onClick={() => openFromSummary("detach")}>Detach plan</Button>
        <Button ref={editTriggerRef} tone="primary" onClick={() => openFromSummary("edit")}>Revise plan</Button>
      </div> : <p className="sp-note">Open this session in the desktop app to attach, revise or detach a plan.</p>)}
      <SessionSummary threadId={threadId} bots={bots} onClose={onNavigate} showHeader={false} showCheckpoint={false} />
      {thread && <SessionCheckpoint threadId={threadId} />}
    </>}
    {view === "fork" && canWrite && plan && <SessionPlanFork threadId={threadId} plan={plan} revision={current.revision} onCancel={close} onStatusChange={handleSubviewStatus} />}
    {view === "history" && <>
      <SessionPlanHistory threadId={threadId} current={current} onStatusChange={handleSubviewStatus} onRestore={canWrite ? (snapshot, revision) => {
        setDraft(snapshot);
        show("edit");
        setNotice(`Draft from revision ${revision}. Nothing has been saved.`);
      } : undefined} />
      <div><Button onClick={close}>Back to plan</Button></div>
    </>}
    {conflict && <Conflict dialogId={dialogId} threadId={threadId} attempt={attempt} revision={current.revision} onCancel={close} onStatusChange={handleSubviewStatus}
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
                  {step.evidence?.trim() && <p className="sp-note">Private note for this session only.</p>}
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
function Conflict({ dialogId, threadId, attempt, revision, onCancel, onUseLatest, base, reviewing, onReview, onCombined, onStatusChange }: {
  dialogId: string;
  base: SessionPlan | null; reviewing: boolean; onReview(): void; onCombined(latest: SessionPlanState, plan: SessionPlan): void;
  threadId: string; attempt: SessionPlan | null; revision: number; onCancel(): void; onUseLatest(latest: SessionPlanState): void;
  onStatusChange?: () => void;
}) {
  const read = useAsync(`plan-conflict:${threadId}:${revision}`, (signal) => readSessionPlan(threadId, signal));
  const [compare, setCompare] = useState(false);
  const review = useRef<HTMLButtonElement>(null);
  const cancelRef = useRef<HTMLButtonElement>(null);
  const wasReviewing = useRef(false);
  const prevStatus = useRef(read.status);
  useLayoutEffect(() => {
    if (prevStatus.current === read.status) return;
    prevStatus.current = read.status;
    onStatusChange?.();
  }, [read.status, onStatusChange]);
  useLayoutEffect(() => {
    if (!reviewing && wasReviewing.current) {
      const dialog = document.getElementById(dialogId);
      if (shouldManageFocus(dialog)) {
        if (focusableButton(review.current)) review.current.focus();
        else focusViewTarget(dialog);
      }
    }
    wasReviewing.current = reviewing;
  }, [reviewing, dialogId]);
  useLayoutEffect(() => {
    if (!compare) return;
    const dialog = document.getElementById(dialogId);
    if (!shouldManageFocus(dialog)) return;
    if (focusableButton(cancelRef.current)) cancelRef.current.focus();
    else focusViewTarget(dialog);
  }, [compare, dialogId]);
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
      <Button ref={cancelRef} onClick={onCancel}>Cancel</Button>
      {compatible && <Button ref={review} onClick={onReview}>Review combined draft</Button>}
      {read.status === "ready" && <Button tone="primary" onClick={() => onUseLatest(read.data)}>Use latest revision</Button>}
    </div>
  </>;
}
