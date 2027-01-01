import { ready } from "../../../lib/sessionPlanSteps";
import { useLayoutEffect, useRef, useState } from "react";
import type { Project, Thread } from "../../../api/types";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import type { SessionPlan } from "../../../generated/SessionPlan";
import { eligiblePlanThread, retainedPlanThread, usePlanStepTarget, type PlanStepTarget } from "../../../product/state/planStep";
import { useConnection, useConnectionKind } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { ToolbarPopover } from "../../pulls";
import { useSharedSessionPlan } from "../session-plan/threadSessionStore";
import { SessionPlanDialog } from "../session-plan/SessionPlanDialog";
import "./sessionFollow.css";

export interface SessionProgress {
  done: number;
  total: number;
  /** The next step that can start; null when none can. */
  next: string | null;
}

function progressOf(plan: SessionPlan): SessionProgress | null {
  if (!plan.steps.length) return null;
  return {
    done: plan.steps.filter((step) => step.completed).length,
    total: plan.steps.length,
    next: plan.steps.find((step) => ready(plan.steps, step))?.title ?? null,
  };
}

function describe(plan: SessionPlan): string {
  const progress = progressOf(plan);
  return progress ? `${plan.title} · ${progress.done}/${progress.total} · ${progress.next ?? "All steps checked"}` : plan.title;
}

function followSubtitle(summary: string | null, threadTitle: string | null | undefined): string | null {
  if (!summary) return null;
  const needle = (threadTitle ?? "").trim().toLowerCase();
  if (!needle) return summary;
  const sep = " · ";
  const idx = summary.indexOf(sep);
  if (idx !== -1 && summary.slice(0, idx).trim().toLowerCase() === needle) {
    return summary.slice(idx + sep.length);
  }
  const trimmed = summary.trimStart();
  if (trimmed.toLowerCase().startsWith(needle)) {
    const after = trimmed.slice(needle.length).trimStart();
    if (after.startsWith("· ")) return after.slice(2);
    if (!after) return "Session plan";
  }
  return summary;
}

export function useSessionHeader(thread: Thread, project: Project | null) {
  const connection = useConnectionKind();
  const projectsFailed = useWorkspace((store) => !!store.projects.error);
  const available = !connection && !projectsFailed && !thread.project_removed && project?.id === thread.project_id;
  const { summary: follow, progress } = useFollow(thread.id, available ? project.id : null);
  return { connection, follow, progress };
}

/** Keep only a mounted title's summary. Never carry a previous project's checklist through a move. */
export function useSessionFollow(threadId: string, projectId: string | null) {
  return useFollow(threadId, projectId).summary;
}

function useFollow(threadId: string, projectId: string | null): { summary: string | null; progress: SessionProgress | null } {
  const read = useSharedSessionPlan(threadId, { enabled: !!projectId, scopeKey: projectId });
  if (projectId && read.status === "error") {
    return { summary: [401, 403, 404, 405].includes(read.error?.status ?? 0) ? null : "Plan unavailable", progress: null };
  }
  const plan = projectId && read.status === "ready" ? read.data?.plan : null;
  return plan ? { summary: describe(plan), progress: progressOf(plan) } : { summary: null, progress: null };
}

/** The plan's progress as one small button; it opens the next step in full, and Session from there. */
function ProgressPill({ progress, summary, onOpenSession }: { progress: SessionProgress; summary: string; onOpenSession(): void }) {
  const [anchor, setAnchor] = useState<HTMLElement | null>(null);
  const { done, total, next } = progress;
  const steps = `${done} of ${total} steps done`;
  return <>
    <button className="session-progress" type="button" aria-haspopup="dialog" aria-expanded={Boolean(anchor)}
      title={summary} aria-label={`Plan progress, ${steps}`}
      onClick={(event) => {
        const target = event.currentTarget;
        setAnchor((was) => (was ? null : target));
      }}>
      <svg width={12} height={12} viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth={2} aria-hidden>
        <circle cx={6} cy={6} r={5} opacity={0.3} />
        {done > 0 ? <circle cx={6} cy={6} r={5} pathLength={total} strokeDasharray={`${done} ${total}`} transform="rotate(-90 6 6)" /> : null}
      </svg>
      {done}/{total}
    </button>
    {anchor ? (
      <ToolbarPopover anchor={anchor} label="Plan progress" align="start" width={300} onClose={() => setAnchor(null)}>
        {(dismiss) => (
          <div className="session-progress-detail">
            <strong>{steps}</strong>
            <p>{next ? `Next: ${next}` : done === total ? "All steps checked" : "No step is ready to start"}</p>
            <button type="button" className="btn" onClick={() => { dismiss(); onOpenSession(); }}>Open Session</button>
          </div>
        )}
      </ToolbarPopover>
    ) : null}
  </>;
}

export function SessionFollowTitle({ thread, summary, progress, narrow, bots }: {
  thread: Pick<Thread, "id" | "title">;
  summary: string | null;
  progress?: SessionProgress | null;
  narrow: boolean;
  bots?: readonly DelegatedBotSummary[];
}) {
  const [openThreadId, setOpenThreadId] = useState<string | null>(null);
  const open = openThreadId === thread.id;
  const target = usePlanStepTarget((state) => state?.thread_id === thread.id ? state : null);
  const admittedRef = useRef<PlanStepTarget | null>(null);
  const offline = useConnectionKind();
  const remote = useConnection((state) => state.remote);
  const project = useWorkspace((state) => {
    if (!target) return null;
    if (admittedRef.current === target) return retainedPlanThread(state, thread.id, target.projectId);
    return eligiblePlanThread(state, thread.id);
  });
  const allowed = Boolean(target && project === target.projectId && !remote && (!offline || admittedRef.current === target));
  useLayoutEffect(() => {
    if (allowed) {
      admittedRef.current = target;
      return;
    }
    admittedRef.current = null;
    if (target) usePlanStepTarget.setState(null, true);
  }, [target, allowed]);
  const subtitle = followSubtitle(summary, thread.title);
  return <>
    <div className="session-follow-title" data-follow={subtitle ? (narrow ? "stacked" : "inline") : undefined}>
      <h1 tabIndex={-1} data-page-title title={thread.title}>{thread.title}</h1>
      {subtitle && (narrow
        ? <span className="session-follow" title={subtitle}>{subtitle}</span>
        : progress
        ? <ProgressPill key={thread.id} progress={progress} summary={subtitle} onOpenSession={() => setOpenThreadId(thread.id)} />
        : <button className="session-follow" type="button" aria-haspopup="dialog" title={subtitle}
            aria-label={`Open Session · ${subtitle}`} onClick={() => setOpenThreadId(thread.id)}>{subtitle}</button>)}
    </div>
    {allowed && target ? <SessionPlanDialog key={JSON.stringify(target)} threadId={thread.id} bots={bots} target={target}
      onClose={() => usePlanStepTarget.setState(null, true)} />
      : open && <SessionPlanDialog threadId={thread.id} bots={bots} onClose={() => setOpenThreadId(null)} />}
  </>;
}
