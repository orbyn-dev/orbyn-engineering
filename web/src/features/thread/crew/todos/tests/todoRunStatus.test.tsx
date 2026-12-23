import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { CrewPolicyRead } from "../../../../../generated/CrewPolicyRead";
import type { SessionWorker } from "../../../../../generated/SessionWorker";
import { auditA11y } from "../../../../crew/shared/a11yAudit.test-support";
import { TodoRunStatus } from "../TodoRunStatus";

const continuous = (over: Partial<CrewPolicyRead> = {}): CrewPolicyRead => ({
  saved_policy: { mode: "continuous", version: 1 },
  effective_policy: { mode: "continuous", version: 1 },
  fallback: false,
  turn_budget: 20,
  chief_wake_ceiling: 20,
  ...over,
});
const worker = (over: Partial<SessionWorker> = {}): SessionWorker => ({
  bot_id: "build",
  bot_name: "Builder",
  group: "running",
  status_label: "Working",
  queue_depth: 0,
  source: "channel",
  worker_thread_id: "w-build",
  turns_used: 24,
  policy: continuous(),
  stop_code: null,
  ...over,
});

describe("To-do run state (continuous-only)", () => {
  it("collapsed running Continuous shows Policy and no stop reason without Finite copy", () => {
    render(<TodoRunStatus expanded={false} name="U2" worker={worker()} policy={continuous()} active />);
    const block = document.querySelector(".cng-todo-run") as HTMLElement;
    expect(block).toHaveAttribute("data-todo-run", "collapsed");
    expect(block).toHaveTextContent("Policy: Continuous · no turn limit");
    expect(block.textContent).not.toMatch(/\bFinite\b/i);
    expect(block).toHaveTextContent("No stop reason while running.");
    expect(block).toHaveTextContent("Last activity");
  });

  it("expanded stopped shows Continue and Stop actions cleanly", () => {
    const onContinue = vi.fn();
    const onStop = vi.fn();
    const w = worker({ group: "waiting", status_label: "Stopped", stop_code: "stopped", turns_used: 24, policy: continuous() });
    const { container } = render(<TodoRunStatus expanded name="U2" worker={w} policy={continuous()} active={false} goalActive onContinue={onContinue} onStop={onStop} />);
    const block = document.querySelector(".cng-todo-run") as HTMLElement;
    expect(block).toHaveAttribute("data-todo-run", "expanded");
    expect(block).toHaveTextContent("Policy: Continuous · no turn limit");
    expect(block).toHaveTextContent("Continue U2 resumes this task explicitly; the goal stays Active.");
    expect(block.textContent).not.toMatch(/\bFinite\b/i);
    fireEvent.click(screen.getByRole("button", { name: "Continue U2" }));
    expect(onContinue).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole("button", { name: "Stop U2" }));
    expect(onStop).toHaveBeenCalledTimes(1);
    expect(auditA11y(container)).toEqual([]);
  });

  it("collapsed running Continuous offers Stop and Last activity", () => {
    const onStop = vi.fn();
    render(<TodoRunStatus expanded={false} name="U2" worker={worker({ last_activity_at: "2026-12-14T10:43:00Z" })} policy={continuous()} active onStop={onStop} />);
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

  it("keeps unknown policy Unknown and never fabricates a stop", () => {
    const w = worker({ turns_used: null, policy: null, stop_code: null, group: "waiting", status_label: "Waiting" });
    render(<TodoRunStatus expanded name="U2" worker={w} policy={null} active={false} />);
    const block = document.querySelector(".cng-todo-run") as HTMLElement;
    expect(block).toHaveAttribute("data-execution-policy", "unknown");
    expect(block).toHaveTextContent("Policy: Unknown");
    expect(block).not.toHaveTextContent("Paused");
  });

  it("collapsed held shows Held reason and does not offer Continue/Stop", () => {
    const w = worker({ group: "waiting", status_label: "Held", stop_code: "restart_interrupted", policy: continuous() });
    render(<TodoRunStatus expanded={false} name="U2" worker={w} policy={continuous()} onContinue={() => {}} onStop={() => {}} />);
    const block = document.querySelector(".cng-todo-run") as HTMLElement;
    expect(block).toHaveTextContent("Held reason: Restart interrupted");
    expect(screen.queryByRole("button")).toBeNull();
  });
});
