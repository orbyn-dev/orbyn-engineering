import { useEffect, useMemo } from "react";
import type { SessionPlan } from "../../../../generated/SessionPlan";
import { AWAKE, topics } from "../../../../lib/dataRefresh";
import { useAsync } from "../../../../lib/useAsync";
import { routeHref } from "../../../../product/state/route";
import { useThreadLogs } from "../../../../product/state/threadLogs";
import { onSessionPlanChanged, readSessionPlan } from "../../api";
import { ToDoDock, type TodoStep } from "./ToDoDock";
import "./todos.css";

/** Converts the attached SessionPlan's steps into the dock's to-do list, keeping source order. */
export function planTodoSteps(plan: SessionPlan | null | undefined): TodoStep[] {
  if (!plan) return [];
  return plan.steps.map((step) => ({
    text: step.title,
    status: step.completed ? "completed" : (step.status ?? "pending"),
  }));
}

/** The Chief's attached plan above the Chief composer; absent or empty plans reserve no space. */
export function ChiefPlanDock({ threadId }: { threadId: string }) {
  const read = useAsync(
    "crew-plan:" + threadId,
    (signal) => readSessionPlan(threadId, signal),
    { refreshOn: topics(AWAKE, "session-plan:" + threadId) },
  );
  const reload = read.reloadNow;
  useEffect(() => {
    return onSessionPlanChanged((id) => {
      if (id === threadId) void reload();
    });
  }, [threadId, reload]);
  const steps = useMemo(() => planTodoSteps(read.data?.plan), [read.data]);
  return <ToDoDock steps={steps} title="To-dos" />;
}

/** Context occupancy and recorded turns for the Chief session itself; cumulative usage stays Unknown. */
export function ChiefStats({ threadId }: { threadId: string }) {
  const log = useThreadLogs((state) => state.logs[threadId]);
  const usage = log?.usage && typeof log.usage === "object" && !Array.isArray(log.usage) ? log.usage : null;
  const used = usage && typeof usage.total_tokens === "number" ? usage.total_tokens : null;
  const window = usage && typeof usage.context_window === "number" && usage.context_window > 0 ? usage.context_window : null;
  const context = used !== null && window !== null ? Math.min(100, Math.max(0, Math.round((used / window) * 100))) : null;
  const turns = log ? Object.keys(log.runs).length : 0;
  return (
    <div className="crew-pane-stats crew-chief-stats" aria-label="Chief of Staff session statistics">
      <span>
        <b>{turns}</b> {turns === 1 ? "turn" : "turns"}
      </span>
      <span>{context === null ? "Context Unknown" : "Context " + context + "%"}</span>
      <span title="Per-session cumulative tokens are not reported here; worker usage is never replaced by a parent total.">
        Cumulative usage Unknown
      </span>
      <span className="crew-stat-note">Steps, cache hit, tok/s: Unknown</span>
      <a href={routeHref({ name: "usage" })}>Usage</a>
    </div>
  );
}
