import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { CrewPolicyRead } from "../../../../../generated/CrewPolicyRead";
import type { SessionWorker } from "../../../../../generated/SessionWorker";
import { PROJECTION_NOTE } from "../../continuity/continuityCopy";
import { auditA11y } from "../../../../crew/shared/a11yAudit.test-support";
import { TodoRunStatus } from "../TodoRunStatus";

const finite = (over: Partial<CrewPolicyRead> = {}): CrewPolicyRead => ({
  saved_policy: { mode: "finite", version: 1 },
  effective_policy: { mode: "finite", version: 1 },
  fallback: false,
  turn_budget: 20,
  chief_wake_ceiling: 4,
  ...over,
});
const continuous = (): CrewPolicyRead => finite({ saved_policy: { mode: "continuous", version: 2 }, effective_policy: { mode: "continuous", version: 2 } });
const fallbackPolicy = (): CrewPolicyRead => finite({ saved_policy: { mode: "finite", version: 2 }, fallback: true });
const worker = (over: Partial<SessionWorker> = {}): SessionWorker => ({
  bot_id: "build", bot_name: "Builder", group: "running", status_label: "Working", queue_depth: 0, source: "channel",
  worker_thread_id: "w-build", turns_used: 24, policy: continuous(), stop_code: null, ...over,
});

describe("Order 5 S2 to-do run state", () => {
  it("collapsed running Continuous shows Policy and no stop reason without inventing a stop", () => {
    render(<TodoRunStatus expanded={false} name="U2" worker={worker()} policy={continuous()} active />);
    const block = document.querySelector(".cng-todo-run") as HTMLElement;
    expect(block).toHaveAttribute("data-todo-run", "collapsed");
    expect(block).toHaveTextContent("Policy: Continuous · no turn limit");
    expect(block).toHaveTextContent("design-ahead read projection");
    expect(block).toHaveTextContent("No stop reason while running.");
    expect(block).toHaveTextContent("Last activity");
    expect(block).not.toHaveTextContent("Stopped · turn budget");
    expect(block).not.toHaveTextContent("Paused");
  });

  it("expanded paused shows pills, turns, the reviewed note, Continue/Stop and projection note", () => {
    const onContinue = vi.fn();
    const onStop = vi.fn();
    const w = worker({ group: "waiting", status_label: "Paused", stop_code: "turn_budget", turns_used: 20, policy: finite() });
    const { container } = render(<TodoRunStatus expanded name="U2" worker={w} policy={finite()} active={false} goalActive onContinue={onContinue} onStop={onStop} />);
    const block = document.querySelector(".cng-todo-run") as HTMLElement;
    expect(block).toHaveAttribute("data-todo-run", "expanded");
    expect(block).toHaveAttribute("data-projection", "policy-turn-budget-stop-label");
    expect(block).toHaveTextContent("Paused");
    expect(block).toHaveTextContent("Stopped · turn budget");
    expect(block).toHaveTextContent("Finite · 20 turns");
    expect(block).toHaveTextContent("Turns 20 of 20 effective window (pauses at step 21)");
    expect(block).toHaveTextContent("Paused at the turn budget (Stopped · turn budget; effective window 20 of 20, pauses at step 21); the goal stays Active; nothing re-runs automatically.");
    expect(block).toHaveTextContent(PROJECTION_NOTE);
    fireEvent.click(screen.getByRole("button", { name: "Continue U2" }));
    expect(onContinue).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole("button", { name: "Stop U2" }));
    expect(onStop).toHaveBeenCalledTimes(1);
    expect(auditA11y(container)).toEqual([]);
  });

  it("uses fallback policy copy and still offers Continue/Stop", () => {
    const fallback = fallbackPolicy();
    const w = worker({ group: "waiting", status_label: "Paused", stop_code: "turn_budget", turns_used: 20, policy: fallback });
    render(<TodoRunStatus expanded name="U2" worker={w} policy={fallback} goalActive onContinue={() => {}} onStop={() => {}} />);
    const block = document.querySelector(".cng-todo-run") as HTMLElement;
    expect(block).toHaveTextContent("Finite fallback · 20 turns");
    expect(block).toHaveTextContent("Paused at the turn budget (Stopped · turn budget; effective window 20 of 20, pauses at step 21); the goal stays Active; nothing re-runs automatically.");
    expect(screen.getByRole("button", { name: "Continue U2" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Stop U2" })).toBeVisible();
  });

  it("omits the goal-stays-Active phrase for a non-goal/direct worker", () => {
    const w = worker({ group: "waiting", status_label: "Paused", stop_code: "turn_budget", turns_used: 20, policy: finite() });
    render(<TodoRunStatus expanded name="U2" worker={w} policy={finite()} onContinue={() => {}} onStop={() => {}} />);
    const block = document.querySelector(".cng-todo-run") as HTMLElement;
    expect(block).toHaveTextContent("nothing re-runs automatically.");
    expect(block).not.toHaveTextContent(/goal stays Active/i);
  });

  it("collapsed running Continuous offers Stop and Last activity", () => {
    const onStop = vi.fn();
    render(<TodoRunStatus expanded={false} name="U2" worker={worker({ last_activity_at: "2026-12-14T10:43:00Z" })} policy={continuous()} active onStop={onStop} />);
    const block = document.querySelector(".cng-todo-run") as HTMLElement;
    expect(block).toHaveTextContent("Last activity");
    fireEvent.click(screen.getByRole("button", { name: "Stop U2" }));
    expect(onStop).toHaveBeenCalledTimes(1);
  });

  it("shows Held reason for restart_interrupted with no auto resume or Continue", () => {
    const w = worker({ group: "waiting", status_label: "Held", stop_code: "restart_interrupted", turns_used: null, policy: continuous() });
    render(<TodoRunStatus expanded name="U2" worker={w} policy={continuous()} onContinue={() => {}} onStop={() => {}} />);
    const block = document.querySelector(".cng-todo-run") as HTMLElement;
    expect(block).toHaveTextContent("Held reason: Restart interrupted");
    expect(screen.queryByRole("button", { name: /Continue/ })).toBeNull();
  });

  it("keeps unknown policy/turns Unknown and never fabricates a stop or 20 of 20", () => {
    const w = worker({ turns_used: null, policy: null, stop_code: null, group: "waiting", status_label: "Waiting" });
    render(<TodoRunStatus expanded name="U2" worker={w} policy={null} active={false} />);
    const block = document.querySelector(".cng-todo-run") as HTMLElement;
    expect(block).toHaveAttribute("data-execution-policy", "unknown");
    expect(block).toHaveTextContent("Policy: Unknown");
    expect(block).not.toHaveTextContent("Paused");
    expect(block).not.toHaveTextContent("20 of 20");
    expect(block).not.toHaveTextContent("Stopped · turn budget");
  });

  it("collapsed held shows Held reason and does not offer Continue/Stop", () => {
    const w = worker({ group: "waiting", status_label: "Held", stop_code: "restart_interrupted", policy: continuous() });
    render(<TodoRunStatus expanded={false} name="U2" worker={w} policy={continuous()} onContinue={() => {}} onStop={() => {}} />);
    const block = document.querySelector(".cng-todo-run") as HTMLElement;
    expect(block).toHaveTextContent("Held reason: Restart interrupted");
    expect(screen.queryByRole("button")).toBeNull();
  });
});
