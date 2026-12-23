import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { CrewPolicyRead } from "../../../../../generated/CrewPolicyRead";
import type { SessionWorker } from "../../../../../generated/SessionWorker";
import { auditA11y } from "../../../../crew/shared/a11yAudit.test-support";
import { buildWorkerRows } from "../sessionRows";
import { WorkerRunDetail } from "../progress/WorkerRunDetail";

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
  bot_name: "U2 · Builder",
  group: "running",
  status_label: "Working",
  queue_depth: 0,
  source: "channel",
  worker_thread_id: "w-build",
  task_id: "task-1",
  plan: [
    { text: "Read the current implementation", status: "completed" },
    { text: "Add the focus trap to the settings dialog", status: "in_progress" },
    { text: "Run the project check", status: "pending" },
  ],
  context_percent: 51,
  cumulative_tokens: BigInt(5_800_000),
  last_activity_at: "2026-12-14T10:43:00Z",
  ...over,
});
const rowOf = (w: SessionWorker) => buildWorkerRows([w], [], Date.parse("2026-12-14T10:50:00Z"))[0]!;

describe("Session worker run detail (continuous-only)", () => {
  it("shows continuous policy/readings and no stop reason while running, with zero Finite strings", () => {
    const { container } = render(<WorkerRunDetail row={rowOf(worker({ policy: continuous(), turns_used: 24 }))} sessionPolicy={continuous()} />);
    const block = document.querySelector(".cng-session-run") as HTMLElement;
    expect(block).toHaveAttribute("data-session-run", "running");
    expect(block).toHaveAttribute("data-execution-policy", "continuous");
    expect(block).toHaveTextContent("Policy: Continuous · no turn limit");
    expect(block.textContent).not.toMatch(/\bFinite\b/i);
    expect(block).toHaveTextContent("No stop reason is recorded while running.");
    expect(block).toHaveTextContent("Current step: Add the focus trap to the settings dialog");
    expect(block).toHaveTextContent(/Last activity .* · Context 51% · Cumulative usage 5,800,000 tokens/);
    expect(block).toHaveTextContent("Turns: Turns 24");
    expect(screen.queryByRole("button", { name: /Continue/ })).toBeNull();
    expect(auditA11y(container)).toEqual([]);
  });

  it("shows explicit Continue for human/generic stops and omits goal claim when not active", () => {
    const onContinue = vi.fn();
    const w = worker({ group: "waiting", status_label: "Stopped", stop_code: "stopped_by_you", turns_used: 24, policy: continuous() });
    const { rerender } = render(<WorkerRunDetail row={rowOf(w)} sessionPolicy={continuous()} goalActive onContinue={onContinue} />);
    const block = document.querySelector(".cng-session-run") as HTMLElement;
    expect(block).toHaveAttribute("data-session-run", "stopped");
    expect(block).toHaveAttribute("data-stop-label", "stopped_by_you");
    expect(block).toHaveTextContent("Stop label: Stopped · Stopped by you · Turns 24");
    expect(block).toHaveTextContent("resumes this task explicitly; the goal stays Active.");
    fireEvent.click(screen.getByRole("button", { name: /Continue/ }));
    expect(onContinue).toHaveBeenCalledTimes(1);

    rerender(<WorkerRunDetail row={rowOf(w)} sessionPolicy={continuous()} goalActive={false} onContinue={onContinue} />);
    expect(block).not.toHaveTextContent(/goal stays Active/i);
  });

  it("hides Continue for Failed and stall stops but keeps it for human/generic stops", () => {
    const cases: { label: string; code: SessionWorker["stop_code"]; expectContinue: boolean }[] = [
      { label: "Failed", code: "failed", expectContinue: false },
      { label: "Stopped · repeated failure", code: "repeated_failure", expectContinue: false },
      { label: "Stopped · unacknowledged stall", code: "unacknowledged_stall", expectContinue: false },
      { label: "Stopped · write outcome unknown", code: "write_outcome_unknown", expectContinue: false },
      { label: "Stopped · stalled", code: "stalled", expectContinue: false },
      { label: "Stopped · Stopped by you", code: "stopped_by_you", expectContinue: true },
      { label: "Stopped", code: "stopped", expectContinue: true },
    ];
    for (const entry of cases) {
      const w = worker({ group: "waiting", status_label: entry.label, stop_code: entry.code, turns_used: 20, policy: continuous() });
      const { unmount } = render(<WorkerRunDetail row={rowOf(w)} sessionPolicy={continuous()} goalActive={false} onContinue={() => {}} />);
      expect(Boolean(screen.queryByRole("button", { name: /Continue/ }))).toBe(entry.expectContinue);
      unmount();
    }
  });

  it("renders Held reason for restart_interrupted with no automatic resume and no Continue", () => {
    const w = worker({ group: "waiting", status_label: "Held", stop_code: "restart_interrupted", turns_used: null, policy: continuous() });
    render(<WorkerRunDetail row={rowOf(w)} sessionPolicy={continuous()} onContinue={() => {}} />);
    const block = document.querySelector(".cng-session-run") as HTMLElement;
    expect(block).toHaveAttribute("data-session-run", "held-reason");
    expect(block).toHaveTextContent("Held reason: Restart interrupted");
    expect(block).toHaveTextContent("Stop label: Restart interrupted");
    expect(screen.queryByRole("button", { name: /Continue/ })).toBeNull();
  });

  it("keeps absent readings Unknown and resolves legacy null saved_policy as Continuous", () => {
    const w = worker({ group: "running", status_label: "Working", plan: [], context_percent: null, cumulative_tokens: null, last_activity_at: null, turns_used: null, policy: null, stop_code: null });
    render(<WorkerRunDetail row={rowOf(w)} sessionPolicy={continuous({ saved_policy: null })} />);
    const block = document.querySelector(".cng-session-run") as HTMLElement;
    expect(block).toHaveTextContent("Policy: Continuous · no turn limit");
    expect(block.textContent).not.toMatch(/\bFinite\b/i);
    expect(block).toHaveTextContent("Current step: Unknown");
    expect(block).toHaveTextContent("Last activity Unknown · Context Unknown · Cumulative usage Unknown");
    expect(block).not.toHaveTextContent("0%");
    expect(block).not.toHaveTextContent("0 tokens");
  });
});
