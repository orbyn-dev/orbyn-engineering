import { type ReactNode, type RefObject, useCallback, useId, useRef, useState } from "react";
import "./todos.css";

export interface TodoStep {
  id?: string;
  text: string;
  owner?: string | null;
  detail?: string | null;
  status?: string | null;
  completed?: boolean;
}

export type TodoState = "completed" | "in_progress" | "pending" | "failed" | "stopped";
export type TodoPillState = "done" | "ongoing" | "idle" | "failed";

export const TODO_PILL_STATE: Record<TodoState, { dot: TodoPillState; label: string }> = {
  completed: { dot: "done", label: "Done" },
  in_progress: { dot: "ongoing", label: "Active" },
  pending: { dot: "idle", label: "Pending" },
  failed: { dot: "failed", label: "Failed" },
  stopped: { dot: "idle", label: "Stopped" },
};

/** One to-do state, with the completed flag winning over a stale provider status. */
export function todoStateOf(step: { text: string; status?: string | null; completed?: boolean }): TodoState {
  if (step.completed === true) return "completed";
  switch (step.status?.trim().toLowerCase()) {
    case "completed":
    case "complete":
    case "done":
      return "completed";
    case "in_progress":
    case "running":
    case "active":
      return "in_progress";
    case "failed":
    case "error":
      return "failed";
    case "cancelled":
    case "canceled":
    case "stopped":
    case "skipped":
      return "stopped";
    default:
      return "pending";
  }
}

function countsOf(steps: readonly TodoStep[]): Record<TodoState, number> {
  const counts: Record<TodoState, number> = { completed: 0, in_progress: 0, failed: 0, stopped: 0, pending: 0 };
  for (const step of steps) counts[todoStateOf(step)] += 1;
  return counts;
}

/** "3 complete · 1 in progress · 6 pending"; zero-count segments are omitted. */
export function todoSummary(steps: readonly TodoStep[]): string {
  const counts = countsOf(steps);
  const parts: string[] = [];
  if (counts.completed > 0) parts.push(counts.completed + " complete");
  if (counts.in_progress > 0) parts.push(counts.in_progress + " in progress");
  if (counts.failed > 0) parts.push(counts.failed + " failed");
  if (counts.stopped > 0) parts.push(counts.stopped + " stopped");
  if (counts.pending > 0) parts.push(counts.pending + " pending");
  return parts.join(" · ");
}

/** Pill copy: "3 done · 1 active · 6 pending"; zero-count segments are omitted. */
export function todoPillSummary(steps: readonly TodoStep[]): string {
  const counts = countsOf(steps);
  const parts: string[] = [];
  if (counts.completed > 0) parts.push(counts.completed + " done");
  if (counts.in_progress > 0) parts.push(counts.in_progress + " active");
  if (counts.pending > 0) parts.push(counts.pending + " pending");
  if (counts.failed > 0) parts.push(counts.failed + " failed");
  if (counts.stopped > 0) parts.push(counts.stopped + " stopped");
  return parts.join(" · ");
}

function TodoTitle({ text, head }: { text: string; head: RefObject<HTMLButtonElement | null> }) {
  const [mode, setMode] = useState<"plain" | "collapsed" | "expanded">("plain");
  const observe = useCallback((element: HTMLElement | null) => {
    if (!element) return;
    const measure = () => {
      // A revealed title wraps instead of overflowing. Keep the button until it fits on one line.
      const button = element.parentElement;
      const wrapped = button?.getAttribute("aria-expanded") === "true"
        && element.clientHeight > parseFloat(getComputedStyle(element).lineHeight);
      const clipped = wrapped || element.scrollWidth > element.clientWidth;
      if (!clipped && button instanceof HTMLButtonElement && button === document.activeElement) {
        head.current?.focus({ preventScroll: true });
      }
      setMode((current) => !clipped ? "plain" : current === "plain" ? "collapsed" : current);
    };
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, [head]);

  // Measure the unpadded text in both states. WebKit counts button padding differently on overflow.
  const title = <span className="crew-todo-content" ref={observe}>{text}</span>;
  if (mode === "plain") return title;
  return (
    <button
      type="button"
      className="crew-todo-disclosure"
      aria-expanded={mode === "expanded"}
      onClick={() => setMode(mode === "expanded" ? "collapsed" : "expanded")}
    >
      {title}
    </button>
  );
}

/**
 * One unified To-do pill above its composer. Renders nothing for zero items (no reserved space);
 * collapsed by default; expands in source order; announces state changes politely. It holds no
 * policy, projection or action chrome: those live on their own run-status and action surfaces.
 */
export function ToDoDock({
  steps,
  title = "To-dos",
  expanded: controlledExpanded,
  onExpandedChange,
  footer,
}: {
  steps: readonly TodoStep[];
  title?: string;
  expanded?: boolean;
  onExpandedChange?: (expanded: boolean) => void;
  footer?: ReactNode;
}) {
  const [uncontrolledExpanded, setUncontrolledExpanded] = useState(false);
  const listId = useId();
  const head = useRef<HTMLButtonElement>(null);
  if (steps.length === 0) return null;

  const expanded = controlledExpanded ?? uncontrolledExpanded;
  const setExpanded = (next: boolean) => {
    if (controlledExpanded === undefined) setUncontrolledExpanded(next);
    onExpandedChange?.(next);
  };
  const summary = todoPillSummary(steps);

  return (
    <section className="crew-todo-pill" aria-label={title}>
      <div className="crew-todo-body">
        <button
          type="button"
          ref={head}
          className="crew-todo-head"
          aria-expanded={expanded}
          aria-controls={expanded ? listId : undefined}
          aria-label={title + " · " + summary}
          onClick={() => setExpanded(!expanded)}
        >
          <span className="crew-todo-lead">
            <svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.35" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
              <path d="M2.5 4.2l1.2 1.2 2.2-2.2M8 4.5h5.5M2.5 8.5l1.2 1.2 2.2-2.2M8 8.8h5.5M2.5 12.8h11" />
            </svg>
          </span>
          <span className="crew-todo-title">{title}</span>
          <span className="crew-todo-progress" aria-live="polite">{summary}</span>
          <span className="crew-todo-chev" aria-hidden="true">
            {expanded ? (
              <svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                <path d="M4 6l4 4 4-4" />
              </svg>
            ) : (
              <svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                <path d="M4 10l4-4 4 4" />
              </svg>
            )}
          </span>
        </button>
        {expanded ? (
          <>
            <ul id={listId} className="crew-todo-list" aria-label={title + " in source order"}>
              {steps.map((step, index) => {
                const pill = TODO_PILL_STATE[todoStateOf(step)];
                return (
                  <li key={step.id ?? String(index)} className="crew-todo-item" data-status={pill.dot}>
                    <span className="crew-todo-glyph" role="img" aria-label={pill.label}>
                      <i className={"crew-todo-dot " + pill.dot} />
                    </span>
                    <TodoTitle key={step.text} text={step.text} head={head} />
                  </li>
                );
              })}
            </ul>
            {footer ? <div className="crew-todo-footer">{footer}</div> : null}
          </>
        ) : null}
      </div>
    </section>
  );
}
