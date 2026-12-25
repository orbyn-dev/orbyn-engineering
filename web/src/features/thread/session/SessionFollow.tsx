import { ready } from "../../../lib/sessionPlanSteps";
import { useEffect, useState } from "react";
import type { Project, Thread } from "../../../api/types";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import type { SessionPlan } from "../../../generated/SessionPlan";
import { useSessionPlan } from "./reads/useSessionPlan";
import { eligiblePlanThread, usePlanStepTarget } from "../../../product/state/planStep";
import { useConnection, useConnectionKind } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { SessionPlanDialog } from "../session-plan/SessionPlanDialog";
import "./sessionFollow.css";

function describe(plan: SessionPlan): string {
  if (!plan.steps.length) return plan.title;
  const completed = plan.steps.filter((step) => step.completed).length;
  const next = plan.steps.find((step) => ready(plan.steps, step));
  return `${plan.title} · ${completed}/${plan.steps.length} · ${next ? next.title : "All steps checked"}`;
}

export function useSessionHeader(thread: Thread, project: Project | null) {
  const connection = useConnectionKind();
  const projectsFailed = useWorkspace((store) => !!store.projects.error);
  const available = !connection && !projectsFailed && !thread.project_removed && project?.id === thread.project_id;
  const follow = useSessionFollow(thread.id, available ? project.id : null);
  return { connection, follow };
}

/** Keep only a mounted title's summary. Never carry a previous project's checklist through a move. */
export function useSessionFollow(threadId: string, projectId: string | null) {
  const read = useSessionPlan(projectId ? threadId : "", projectId);
  if (!projectId || read.refreshing) return null;
  if (read.error) return [401, 403, 404, 405].includes(read.error.status) ? null : "Plan unavailable";
  return read.data?.plan ? describe(read.data.plan) : null;
}

export function SessionFollowTitle({ thread, summary, narrow, bots }: {
  thread: Pick<Thread, "id" | "title">;
  summary: string | null;
  narrow: boolean;
  bots?: readonly DelegatedBotSummary[];
}) {
  const [open, setOpen] = useState(false);
  const target = usePlanStepTarget((state) => state?.thread_id === thread.id ? state : null);
  const project = useWorkspace((state) => target && eligiblePlanThread(state, thread.id));
  const offline = useConnectionKind();
  const remote = useConnection((state) => state.remote);
  const allowed = target && project === target.projectId && !offline && !remote;
  useEffect(() => {
    if (target && !allowed) usePlanStepTarget.setState(null, true);
  }, [target, allowed]);
  return <>
    <div className="session-follow-title" data-follow={summary ? "true" : undefined}>
      <h1 tabIndex={-1} data-page-title title={thread.title}>{thread.title}</h1>
      {summary && (narrow
        ? <span className="session-follow" title={summary}>{summary}</span>
        : <button className="session-follow" type="button" aria-haspopup="dialog" title={summary}
            aria-label={`Open Session · ${summary}`} onClick={() => setOpen(true)}>{summary}</button>)}
    </div>
    {allowed ? <SessionPlanDialog key={JSON.stringify(target)} threadId={thread.id} bots={bots} target={target}
      onClose={() => usePlanStepTarget.setState(null, true)} />
      : open && <SessionPlanDialog threadId={thread.id} bots={bots} onClose={() => setOpen(false)} />}
  </>;
}
