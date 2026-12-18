import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { CrewPolicyRead } from "../../../../../generated/CrewPolicyRead";
import type { SessionWorker } from "../../../../../generated/SessionWorker";
import { PROJECTION_NOTE } from "../../continuity/continuityCopy";
import { auditA11y } from "../../../../crew/shared/a11yAudit.test-support";
import { buildWorkerRows } from "../sessionRows";
import { WorkerRunDetail } from "../progress/WorkerRunDetail";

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
  bot_id: "build", bot_name: "U2 · Builder", group: "running", status_label: "Working", queue_depth: 0, source: "channel",
  worker_thread_id: "w-build", task_id: "task-1",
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

describe("Order 5 S2 session worker run detail", () => {
  it("shows continuous policy/readings and no stop reason while running", () => {
    const { container } = render(<WorkerRunDetail row={rowOf(worker({ policy: continuous(), turns_used: 24 }))} sessionPolicy={continuous()} />);
    const block = document.querySelector(".cng-session-run") as HTMLElement;
    expect(block).toHaveAttribute("data-session-run", "running");
    expect(block).toHaveAttribute("data-execution-policy", "continuous");
    expect(block).toHaveTextContent("Policy: Continuous · no turn limit");
    expect(block).toHaveTextContent("saved turn limit 20 kept for a switch back to Finite");
    expect(block).toHaveTextContent("design-ahead read projection");
    expect(block).toHaveTextContent("No stop reason is recorded while running.");
    expect(block).toHaveTextContent("Current step: Add the focus trap to the settings dialog");
    expect(block).toHaveTextContent(/Last activity .* · Context 51% · Cumulative usage 5,800,000 tokens/);
    expect(block).toHaveTextContent("Worker-session readings; never parent or attempt totals.");
    expect(block).toHaveTextContent("Turns: Turns 24 of 20");
    expect(screen.queryByRole("button", { name: /Continue/ })).toBeNull();
    expect(block).not.toHaveTextContent("Verified on this device");
    expect(auditA11y(container)).toEqual([]);
  });

  it("shows the stopped-at-budget pills, stop label, turns and explicit Continue", () => {
    const onContinue = vi.fn();
    const w = worker({ group: "waiting", status_label: "Paused", stop_code: "turn_budget", turns_used: 20, policy: finite() });
    render(<WorkerRunDetail row={rowOf(w)} sessionPolicy={finite()} goalActive onContinue={onContinue} />);
    const block = document.querySelector(".cng-session-run") as HTMLElement;
    expect(block).toHaveAttribute("data-session-run", "paused-turn-budget");
    expect(block).toHaveAttribute("data-stop-label", "turn_budget");
    expect(block).toHaveTextContent("Paused");
    expect(block).toHaveTextContent("Stopped · turn budget");
    expect(block).toHaveTextContent("Finite · 20 turns");
    expect(block).toHaveTextContent("Stop label: Stopped · turn budget · Turns 20 of 20 effective window (turns_used + step_count − 1); pauses at step 21");
    expect(block).toHaveTextContent("No automatic replacement attempt is started.");
    expect(block).toHaveTextContent("Continue");
    expect(block).toHaveTextContent("resets this task’s turn window (turns_used) and starts another 20-turn window explicitly; the goal stays Active.");
    expect(block).toHaveTextContent(PROJECTION_NOTE);
    fireEvent.click(screen.getByRole("button", { name: /Continue/ }));
    expect(onContinue).toHaveBeenCalledTimes(1);
  });

  it("uses the launch fallback policy and fallback Continue copy; no rewrite control", () => {
    const fallback = fallbackPolicy();
    const w = worker({ group: "waiting", status_label: "Paused", stop_code: "turn_budget", turns_used: 20, policy: fallback });
    render(<WorkerRunDetail row={rowOf(w)} sessionPolicy={fallback} onContinue={() => {}} />);
    const block = document.querySelector(".cng-session-run") as HTMLElement;
    expect(block).toHaveAttribute("data-execution-policy", "finite-fallback");
    expect(block).toHaveTextContent("Finite fallback · 20 turns");
    expect(block).toHaveTextContent("no automatic replacement attempt is started; the saved policy stays version 2.");
    expect(screen.queryByRole("button", { name: /rewrite.*Finite/i })).toBeNull();
  });

  it("omits the goal-stays-Active phrase when the goal is not explicitly active", () => {
    const w = worker({ group: "waiting", status_label: "Paused", stop_code: "turn_budget", turns_used: 20, policy: finite() });
    render(<WorkerRunDetail row={rowOf(w)} sessionPolicy={finite()} onContinue={() => {}} />);
    const block = document.querySelector(".cng-session-run") as HTMLElement;
    expect(block).toHaveTextContent("starts another 20-turn window explicitly.");
    expect(block).not.toHaveTextContent(/goal stays Active/i);
  });

  it("hides Continue for Failed and E1/E2 exhausted or stalled stops but keeps it for human stops", () => {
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
      const w = worker({ group: "waiting", status_label: entry.label, stop_code: entry.code, turns_used: 20, policy: finite() });
      const { unmount } = render(<WorkerRunDetail row={rowOf(w)} sessionPolicy={finite()} goalActive={false} onContinue={() => {}} />);
      expect(Boolean(screen.queryByRole("button", { name: /Continue/ }))).toBe(entry.expectContinue);
      unmount();
    }
  });

  it("uses the actual saved fallback version, not a hardcoded 2", () => {
    const v3 = finite({ saved_policy: { mode: "finite", version: 3 }, turn_budget: 20, fallback: true });
    const w = worker({ group: "waiting", status_label: "Paused", stop_code: "turn_budget", turns_used: 20, policy: v3 });
    render(<WorkerRunDetail row={rowOf(w)} sessionPolicy={v3} goalActive onContinue={() => {}} />);
    const block = document.querySelector(".cng-session-run") as HTMLElement;
    expect(block).toHaveTextContent("the saved policy stays version 3.");
    expect(block).not.toHaveTextContent("stays version 2");
  });

  it("renders Held reason for restart_interrupted with no automatic resume and no Continue", () => {
    const w = worker({ group: "waiting", status_label: "Held", stop_code: "restart_interrupted", turns_used: null, policy: continuous() });
    render(<WorkerRunDetail row={rowOf(w)} sessionPolicy={continuous()} onContinue={() => {}} />);
    const block = document.querySelector(".cng-session-run") as HTMLElement;
    expect(block).toHaveAttribute("data-session-run", "held-reason");
    expect(block).toHaveTextContent("Held reason: Restart interrupted");
    expect(block).toHaveTextContent("Stop label: Restart interrupted");
    expect(block).not.toHaveTextContent("No automatic replacement attempt is started.");
    expect(screen.queryByRole("button", { name: /Continue/ })).toBeNull();
  });

  it("keeps absent/zero readings Unknown and never fabricates 20 of 20 or 0 tokens", () => {
    const w = worker({ group: "running", status_label: "Working", plan: [], context_percent: null, cumulative_tokens: null, last_activity_at: null, turns_used: null, policy: null, stop_code: null });
    render(<WorkerRunDetail row={rowOf(w)} sessionPolicy={finite({ saved_policy: null, turn_budget: 20 })} />);
    const block = document.querySelector(".cng-session-run") as HTMLElement;
    expect(block).toHaveTextContent("Policy: Finite · 20 turns");
    expect(block).toHaveTextContent("Current step: Unknown");
    expect(block).toHaveTextContent("Last activity Unknown · Context Unknown · Cumulative usage Unknown");
    expect(block).not.toHaveTextContent("20 of 20");
    expect(block).not.toHaveTextContent("0%");
    expect(block).not.toHaveTextContent("0 tokens");
  });
});
