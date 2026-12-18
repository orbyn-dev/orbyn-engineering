import { ChevronDown, ChevronUp } from "lucide-react";
import { useId, useState, type ReactNode } from "react";
import "./todos.css";

export interface TodoStep {
  id?: string;
  text: string;
  owner?: string | null;
  detail?: string | null;
  status?: string | null;
}

export type TodoState = "completed" | "in_progress" | "pending" | "failed" | "stopped";

const STATE_LABEL: Record<TodoState, string> = {
  completed: "Complete",
  in_progress: "In progress",
  pending: "Pending",
  failed: "Failed",
  stopped: "Stopped",
};

/** One to-do state, with the completed flag winning over a stale provider status. */
export function todoStateOf(step: { text: string; status?: string | null; completed?: boolean }): TodoState {
  if (step.completed === true || step.status === "completed") return "completed";
  if (step.status === "in_progress") return "in_progress";
  if (step.status === "failed") return "failed";
  if (step.status === "cancelled" || step.status === "stopped") return "stopped";
  return "pending";
}

/** "3 complete · 1 in progress · 6 pending"; zero-count segments are omitted. */
export function todoSummary(steps: readonly (TodoStep & { completed?: boolean })[]): string {
  const counts: Record<TodoState, number> = { completed: 0, in_progress: 0, failed: 0, stopped: 0, pending: 0 };
  for (const step of steps) counts[todoStateOf(step)] += 1;
  const parts: string[] = [];
  if (counts.completed > 0) parts.push(counts.completed + " complete");
  if (counts.in_progress > 0) parts.push(counts.in_progress + " in progress");
  if (counts.failed > 0) parts.push(counts.failed + " failed");
  if (counts.stopped > 0) parts.push(counts.stopped + " stopped");
  if (counts.pending > 0) parts.push(counts.pending + " pending");
  return parts.join(" · ");
}

/**
 * One local to-do list above its composer. Renders nothing for zero items (no reserved space);
 * collapsed by default; expands in source order; announces state changes politely.
 */
export function ToDoDock({
  steps,
  title = "To-dos",
  actions,
  runStatus,
}: {
  steps: readonly TodoStep[];
  title?: string;
  actions?: ReactNode;
  /** Pass 642: run-state line/details for the dock (collapsed vs expanded); omitted for the Chief plan. */
  runStatus?: (expanded: boolean) => ReactNode;
}) {
  const [expanded, setExpanded] = useState(false);
  const [openDetails, setOpenDetails] = useState<ReadonlySet<string>>(() => new Set());
  const listId = useId();
  if (steps.length === 0) return null;

  const summary = todoSummary(steps);
  const hasFailed = steps.some((step) => todoStateOf(step) === "failed");
  const hasActive = steps.some((step) => todoStateOf(step) === "in_progress");

  const toggleDetail = (key: string) => {
    setOpenDetails((previous) => {
      const next = new Set(previous);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });
  };

  return (
    <div
      className="crew-todo-dock"
      data-has-failed={hasFailed || undefined}
      data-has-active={(!hasFailed && hasActive) || undefined}
    >
      <div className="crew-todo-bar">
        <button
          type="button"
          className="crew-todo-head"
          aria-expanded={expanded}
          aria-controls={expanded ? listId : undefined}
          aria-label={title + " · " + summary}
          onClick={() => setExpanded((open) => !open)}
        >
          <b>{title}</b>
          <span className="crew-todo-summary" aria-live="polite">{summary}</span>
          <span className="chev" aria-hidden="true">{expanded ? <ChevronDown size={12} /> : <ChevronUp size={12} />}</span>
        </button>
        {actions}
      </div>
      {runStatus ? runStatus(expanded) : null}
      {expanded ? (
        <ul id={listId} className="crew-todo-list" aria-label={title + " in source order"}>
          {steps.map((step, index) => {
            const state = todoStateOf(step);
            const rowKey = step.id ?? String(index);
            const detail = step.detail?.trim() ?? "";
            const hasDetail = detail !== "" && detail !== step.text.trim();
            const detailOpen = hasDetail && openDetails.has(rowKey);
            return (
              <li key={rowKey} data-status={state}>
                <span className={"crew-todo-state " + state}>{STATE_LABEL[state]}</span>
                <div className="crew-todo-main">
                  <div className="crew-todo-row-line">
                    <span className="crew-todo-text">{step.text}</span>
                    {step.owner ? <span className="crew-todo-owner">@{step.owner}</span> : null}
                    {hasDetail ? (
                      <button
                        type="button"
                        className="crew-todo-detail-btn"
                        aria-expanded={detailOpen}
                        aria-label={(detailOpen ? "Hide note for " : "Show note for ") + step.text}
                        onClick={() => toggleDetail(rowKey)}
                      >
                        {detailOpen ? "Hide note" : "Note"}
                      </button>
                    ) : null}
                  </div>
                  {detailOpen ? <p className="crew-todo-detail">{detail}</p> : null}
                </div>
              </li>
            );
          })}
        </ul>
      ) : null}
    </div>
  );
}
