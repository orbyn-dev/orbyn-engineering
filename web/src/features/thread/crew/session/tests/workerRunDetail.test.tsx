import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { CrewPolicyRead } from "../../../../../generated/CrewPolicyRead";
import type { SessionTask } from "../../../../../generated/SessionTask";
import type { SessionWorker } from "../../../../../generated/SessionWorker";
import { auditA11y } from "../../../../crew/shared/a11yAudit.test-support";
import { buildTaskRows, buildWorkerRows } from "../sessionRows";
import { TaskSection } from "../TaskSection";
import { WorkerSection } from "../WorkerSection";
import { WorkerRunDetail } from "../progress/WorkerRunDetail";

const continuous = (over: Partial<CrewPolicyRead> = {}): CrewPolicyRead => ({
  saved_policy: { mode: "continuous", version: 1 },
  effective_policy: { mode: "continuous", version: 1 },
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

  it("UX-554: maps restart_interrupted to a held badge in WorkerSection while keeping Failed for confirmed failures", () => {
    const held = worker({
      bot_id: "build",
      bot_name: "Builder",
      worker_thread_id: "w-held",
      group: "attention",
      status_label: "Restart interrupted",
      stop_code: "restart_interrupted",
      turns_used: null,
      policy: continuous(),
    });
    const failed = worker({
      bot_id: "qa",
      bot_name: "QA",
      worker_thread_id: "w-failed",
      group: "attention",
      status_label: "Failed",
      stop_code: "failed",
      failure_event_id: "evt-fail-1",
      turns_used: null,
      policy: continuous(),
    });
    render(<WorkerSection rows={buildWorkerRows([held, failed], [], Date.parse("2026-12-14T10:50:00Z"))} onOpenBot={() => {}} policy={continuous()} />);

    const items = screen.getAllByRole("listitem");
    const heldItem = items.find((item) => item.textContent?.includes("Builder"))!;
    expect(heldItem).toHaveAttribute("data-worker-state", "waiting");
    expect(heldItem).toHaveTextContent("Held");
    expect(heldItem).not.toHaveTextContent(/\bFailed\b/);
    fireEvent.click(heldItem.querySelector("button.crew-sp-row")!);
    const heldBadge = heldItem.querySelector(".crew-sp-pstate")!;
    expect(heldBadge).toHaveAttribute("data-parallel-state", "waiting");
    expect(heldBadge).toHaveTextContent("Held · Restart interrupted");
    expect(heldItem).toHaveTextContent("Held reason: Restart interrupted");
    expect(heldItem).not.toHaveTextContent(/\bFailed\b/);

    const failedItem = items.find((item) => item.textContent?.includes("QA"))!;
    expect(failedItem).toHaveAttribute("data-worker-state", "failed");
    fireEvent.click(failedItem.querySelector("button.crew-sp-row")!);
    const failedBadge = failedItem.querySelector(".crew-sp-pstate")!;
    expect(failedBadge).toHaveAttribute("data-parallel-state", "failed");
    expect(failedBadge).toHaveTextContent("Failed");
  });

  it("UX-540: gates TaskSection completion copy on completed task state while preserving verified and unknown completed states", () => {
    const tasks: SessionTask[] = [
      { id: "t-run-pending", title: "Active pending check", kind: "implement", state: "in_progress", depends_on: [], blocked_by: [], attempts: [], verification: "pending", owner_bot_id: "U2", owner_bot_name: "U2" },
      { id: "t-run-verified", title: "Active contradictory verified", kind: "implement", state: "in_progress", depends_on: [], blocked_by: [], attempts: [], verification: "verified", owner_bot_id: "U2", owner_bot_name: "U2" },
      { id: "t-done-unknown", title: "Done without proof", kind: "implement", state: "completed", depends_on: [], blocked_by: [], attempts: [], verification: "unknown", owner_bot_id: "U2", owner_bot_name: "U2" },
      { id: "t-done-verified", title: "Done with proof", kind: "implement", state: "completed", depends_on: [], blocked_by: [], verification: "verified", owner_bot_id: "U2", owner_bot_name: "U2",
        attempts: [{ task_id: "a9", bot_id: "U2", bot_name: "U2", state: "succeeded", superseded: false, evidence: "pytest passed (42/42)" }] },
    ];
    const rows = buildTaskRows(tasks);
    const renderExpanded = (expandedTaskId: string) =>
      render(<TaskSection rows={rows} tasks={tasks} goal={null} expandedTaskId={expandedTaskId} onToggleTask={() => {}} onOpenBot={() => {}} threadId="lead" onRefresh={() => {}} />);

    const r1 = renderExpanded("t-run-pending");
    const d1 = screen.getByLabelText("Shared task Active pending check");
    expect(d1).toHaveTextContent("Verification pending");
    expect(d1).not.toHaveTextContent("Checklist complete");
    r1.unmount();

    const r2 = renderExpanded("t-run-verified");
    const d2 = screen.getByLabelText("Shared task Active contradictory verified");
    expect(d2).not.toHaveTextContent("The task is complete");
    expect(d2).toHaveTextContent("Verification is not established while this task is incomplete.");
    r2.unmount();

    const r3 = renderExpanded("t-done-unknown");
    expect(screen.getByLabelText("Shared task Done without proof")).toHaveTextContent("Completed · Verification unknown");
    r3.unmount();

    const r4 = renderExpanded("t-done-verified");
    expect(screen.getByLabelText("Shared task Done with proof")).toHaveTextContent("Verified");
    r4.unmount();
  });
});
