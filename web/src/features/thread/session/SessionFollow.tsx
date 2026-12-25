import { ready } from "../../../lib/sessionPlanSteps";
import { useEffect, useState } from "react";
import type { Project, Thread } from "../../../api/types";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import type { SessionPlan } from "../../../generated/SessionPlan";
import { AWAKE, topics } from "../../../lib/dataRefresh";
import { useAsync } from "../../../lib/useAsync";
import { eligiblePlanThread, usePlanStepTarget } from "../../../product/state/planStep";
import { useConnection, useConnectionKind } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { onSessionPlanChanged, readChatHint, readSessionPlan } from "../api";
import { SessionPlanDialog } from "../session-plan/SessionPlanDialog";
import "./sessionFollow.css";

function describe(plan: SessionPlan): string {
  if (!plan.steps.length) return plan.title;
  const completed = plan.steps.filter((step) => step.completed).length;
  const next = plan.steps.find((step) => ready(plan.steps, step));
  return `${plan.title} · ${completed}/${plan.steps.length} · ${next ? next.title : "All steps checked"}`;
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
  const follow = useSessionFollow(thread.id, available ? project.id : null);
  return { connection, follow };
}

/** Keep only a mounted title's summary. Never carry a previous project's checklist through a move. */
export function useSessionFollow(threadId: string, projectId: string | null) {
  const scope = JSON.stringify(["session-follow", projectId, threadId]);
  const read = useAsync(scope, async (signal, context) => {
    const summary = await readChatHint(scope, async () => {
      const { plan } = await readSessionPlan(threadId, signal, { share: !context.background && !context.force });
      return plan ? describe(plan) : null;
    }, (value) => value === null, () => null, signal, context.force || context.background);
    return { scope, summary };
  }, { enabled: !!projectId, fresh: true, refreshOn: topics(AWAKE, `session-plan:${threadId}`) });
  const reload = read.reloadNow;
  useEffect(() => {
    if (!projectId) return;
    return onSessionPlanChanged((id) => { if (id === threadId) void reload(); });
  }, [threadId, projectId, reload]);
  if (!projectId) return null;
  if (read.status === "error") return [401, 403, 404, 405].includes(read.error.status) ? null : "Plan unavailable";
  return read.data?.scope === scope ? read.data.summary : null;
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
  const subtitle = followSubtitle(summary, thread.title);
  return <>
    <div className="session-follow-title" data-follow={subtitle ? "true" : undefined}>
      <h1 tabIndex={-1} data-page-title title={thread.title}>{thread.title}</h1>
      {subtitle && (narrow
        ? <span className="session-follow" title={subtitle}>{subtitle}</span>
        : <button className="session-follow" type="button" aria-haspopup="dialog" title={subtitle}
            aria-label={`Open Session · ${subtitle}`} onClick={() => setOpen(true)}>{subtitle}</button>)}
    </div>
    {allowed ? <SessionPlanDialog key={JSON.stringify(target)} threadId={thread.id} bots={bots} target={target}
      onClose={() => usePlanStepTarget.setState(null, true)} />
      : open && <SessionPlanDialog threadId={thread.id} bots={bots} onClose={() => setOpen(false)} />}
  </>;
}
