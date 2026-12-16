import { ChevronDown, ChevronUp } from "lucide-react";
import { useState } from "react";
import "./todos.css";

export interface TodoStep {
  text: string;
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
export function ToDoDock({ steps, title = "To-dos" }: { steps: readonly TodoStep[]; title?: string }) {
  const [expanded, setExpanded] = useState(false);
  if (steps.length === 0) return null;
  return (
    <div className="crew-todo-dock">
      <button
        type="button"
        className="crew-todo-head"
        aria-expanded={expanded}
        aria-label={title + " · " + todoSummary(steps)}
        onClick={() => setExpanded((open) => !open)}
      >
        <b>{title}</b>
        <span className="crew-todo-summary" aria-live="polite">{todoSummary(steps)}</span>
        <span className="chev" aria-hidden="true">{expanded ? <ChevronDown size={12} /> : <ChevronUp size={12} />}</span>
      </button>
      {expanded ? (
        <ul className="crew-todo-list" aria-label={title + " in source order"}>
          {steps.map((step, index) => {
            const state = todoStateOf(step);
            return (
              <li key={index} data-status={state}>
                <span className={"crew-todo-state " + state}>{STATE_LABEL[state]}</span>
                <span className="crew-todo-text">{step.text}</span>
              </li>
            );
          })}
        </ul>
      ) : null}
    </div>
  );
}
