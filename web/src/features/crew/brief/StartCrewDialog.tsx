// The Start a crew dialog (frames block-ask-crew and block-start-crew): one failed command block becomes the person's
// goal and brief. Nothing starts until Start crew is pressed, evidence is ids only, and the service reads and redacts
// the block itself. The success toast's link opens the new task on the Taskboard.
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import type { CrewPlanStepRef } from "../../../generated/CrewPlanStepRef";
import { toFailure } from "../../../lib/useAsync";
import { X } from "lucide-react";
import { navigate } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { Button, Field, IconButton, Pill } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { startCrewFromBrief } from "../writes/api";
import {
  BRIEF_MAX,
  GOAL_MAX,
  briefFor,
  evidenceLine,
  failureOf,
  goalFor,
  startBody,
  type CrewBriefBlock,
  type CrewBriefProject,
} from "./model";
import "./brief.css";

interface PlanHandoff {
  reference: CrewPlanStepRef;
  title: string;
  constraints: string;
  acceptance?: string;
  reviewed: boolean;
  conflict(busy: boolean, onReviewed: () => void): ReactNode;
  onCreated(task: { taskId: string; state: "assigned" | "running" | "failed" }): void;
}

interface CheckReview {
  number: number;
  head: string;
  verify(): Promise<void>;
}

type StartProps = { project: CrewBriefProject; onClose(): void; fallbackFocus?: () => HTMLElement | null } & (
  | { block: CrewBriefBlock; handoff?: never; review?: never }
  | { block?: never; handoff: PlanHandoff; review?: CheckReview }
  | { block?: never; handoff?: never; review: CheckReview }
);

export function StartCrewDialog({ project, block, handoff, review, onClose, fallbackFocus }: StartProps) {
  const pushToast = useUi((state) => state.pushToast);
  const [goal, setGoal] = useState(() => block ? goalFor(block) : review ? `Investigate failing checks on PR #${review.number}` : "Complete the selected session plan step");
  const [brief, setBrief] = useState(() => block ? briefFor(block, project.name) : review
    ? `Inspect the checks for PR #${review.number} at ${review.head}. Verify the affected revision before making changes. Report what you verified.`
    : "Work on the selected step within the plan constraints. Report what you verified.");
  const [attach, setAttach] = useState(Boolean(block));
  // The goal and brief belong to this mounted dialog. Only an explicit review
  // replaces the stale reference. Each newer revision can conflict again.
  const [rejected, setRejected] = useState<"task_busy" | "session_plan_conflict" | null>(null);
  const stale = rejected !== null;
  const reviewed = handoff?.reviewed && !stale;
  const reviewNotice = useRef<HTMLParagraphElement>(null);
  const conflict = useRef<HTMLDivElement>(null);
  const briefRef = useRef<HTMLTextAreaElement>(null);
  const prevAttachRef = useRef(attach);
  useLayoutEffect(() => {
    if (stale) conflict.current?.focus();
    else if (reviewed) reviewNotice.current?.focus();
  }, [stale, reviewed]);
  useLayoutEffect(() => {
    const wasAttached = prevAttachRef.current;
    prevAttachRef.current = attach;
    if (wasAttached && !attach) {
      const active = document.activeElement;
      if (active === null || active === document.body) {
        briefRef.current?.focus({ preventScroll: true });
      }
    }
  }, [attach]);
  const [busy, setBusy] = useState(false);
  const [tooSoon, setTooSoon] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const gap = useRef<ReturnType<typeof setTimeout> | null>(null);
  const running = useRef(false);
  const empty = goal.trim() === "" || brief.trim() === "";

  useEffect(() => () => {
    if (gap.current !== null) clearTimeout(gap.current);
  }, []);

  const armGap = () => {
    if (gap.current !== null) clearTimeout(gap.current);
    setTooSoon(true);
    gap.current = setTimeout(() => {
      gap.current = null;
      setTooSoon(false);
    }, 5000);
  };

  const submit = async () => {
    if (running.current || tooSoon || stale || empty) return;
    running.current = true;
    setBusy(true);
    setError(null);
    try {
      await review?.verify();
      const answer = await startCrewFromBrief(startBody({
        project: project.id,
        goal: goal.trim(),
        brief: brief.trim(),
        planStep: handoff?.reference,
        evidence: block && attach
          ? { kind: "terminal_block", thread: block.thread, terminal: block.terminal, block: block.block }
          : null,
        profile: null,
        seenRevision: null,
        ackGrants: [],
      }));
      onClose();
      if (handoff) {
        handoff.onCreated({ taskId: answer.task_id, state: answer.card?.could_not_start ? "failed" :
          answer.card?.state === "running" ? "running" : "assigned" });
        return;
      }
      pushToast(
        "Crew started.",
        "done",
        { label: "Open on the board", run: () => navigate({ name: "crew", tab: "activity", task: answer.task_id }) },
        { durationMs: 12_000 },
      );
    } catch (failure) {
      const issue = toFailure(failure);
      if (handoff && issue.status === 409 && (issue.code === "session_plan_conflict" || issue.code === "task_busy")) {
        setRejected(issue.code);
        return;
      }
      if (handoff && issue.code === "not_found") {
        setError("This session plan is no longer available in this project.");
        return;
      }
      const mapped = failureOf(failure);
      if (mapped.tooSoon) armGap();
      setError(mapped.message);
    } finally {
      running.current = false;
      setBusy(false);
    }
  };

  return (
    <Dialog
      title="Start a crew"
      onClose={onClose}
      fallbackFocus={fallbackFocus}
      busy={busy}
      footer={
        <>
          <Button onClick={onClose} disabled={busy}>Cancel</Button>
          <Button tone="primary" busy={busy} disabled={busy || tooSoon || stale || empty} onClick={() => void submit()}>
            Start crew
          </Button>
        </>
      }
    >
      {review && !handoff && <p className="field-hint">{project.name} · PR #{review.number} · {review.head.slice(0, 7)}</p>}
      {handoff && <>
        {reviewed && <p ref={reviewNotice} tabIndex={-1} role="status">Review the latest step and your draft before starting Crew.</p>}
        <p><strong>{project.name}</strong> · Revision {handoff.reference.revision}</p>
        <p className="field-hint">Crew receives the goal and brief below. The first worker receives the step, its acceptance check if provided, and constraints. Evidence notes stay private. The checklist stays unchanged.</p>
        <div className="start-crew-step"><strong>Step</strong>{handoff.title}</div>
        {(reviewed || handoff.acceptance?.trim()) && <div className="start-crew-step"><strong>Acceptance check</strong>
          {handoff.acceptance?.trim() ? handoff.acceptance : "None"}</div>}
        <div className="start-crew-step"><strong>Constraints</strong>{handoff.constraints || "None"}</div>
      </>}
      <Field label="Goal">
        {(field) => (
          <input
            {...field}
            className="dialog-field"
            data-dialog-focus
            value={goal}
            maxLength={GOAL_MAX}
            disabled={busy}
            autoComplete="off"
            spellCheck={false}
            onChange={(event) => setGoal(event.target.value)}
          />
        )}
      </Field>
      <Field label="Brief">
        {(field) => (
          <textarea
            {...field}
            ref={briefRef}
            rows={6}
            value={brief}
            maxLength={BRIEF_MAX}
            disabled={busy}
            onChange={(event) => setBrief(event.target.value)}
          />
        )}
      </Field>
      {block && attach ? (
        <div className="start-crew-evidence">
          <Pill tone="neutral">{evidenceLine(block)}</Pill>
          <IconButton
            label="Remove terminal output"
            disabled={busy}
            onClick={() => setAttach(false)}
          >
            <X size={14} aria-hidden />
          </IconButton>
        </div>
      ) : null}
      {block && <p className="field-hint">Secrets are hidden before this is sent.</p>}
      {stale && <div className="start-crew-conflict" tabIndex={-1} ref={conflict}>{handoff?.conflict(rejected === "task_busy", () => setRejected(null))}</div>}
      <p className="start-crew-note">
        <Pill tone="accent">Preview</Pill>
        Workers run as you, with your machine's permissions.
      </p>
      {error ? <p className="field-error" role="alert">{error}</p> : null}
    </Dialog>
  );
}
