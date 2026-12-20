import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { CrewPolicyRead } from "../../../../../generated/CrewPolicyRead";
import { RunStateCard, type WorkerRunRead } from "../RunStateCard";
import { StoppedRunCard } from "../StoppedRunCard";
import { DirectStopNotice } from "../DirectStopNotice";
import { WorkerRunDetail } from "../../session/progress/WorkerRunDetail";
import { TodoRunStatus } from "../../todos/TodoRunStatus";
import { DelegatedWorkSection } from "../../completion/delegatedWork";
import { ActivityRunRows } from "../../../../crew/home/continuity/ActivityRunRows";
import { buildActivityRunRows } from "../../../../crew/home/continuity/activityRunRowsModel";
import { RunProofDetail } from "../../../../crew/runpage/proof/RunProofDetail";
import { runPage, taskDetail } from "../../../../crew/runpage/fixture";
import { buildWorkerRows } from "../../session/sessionRows";
import type { SessionWorker } from "../../../../../generated/SessionWorker";
import { auditA11y } from "../../../../crew/shared/a11yAudit.test-support";
import { StopTaskDialog, type StopRequest } from "../StopTaskDialog";
const finite = (over: Partial<CrewPolicyRead> = {}): CrewPolicyRead => ({
  saved_policy: { mode: "finite", version: 1 },
  effective_policy: { mode: "finite", version: 1 },
  fallback: false,
  turn_budget: 20,
  chief_wake_ceiling: 4,
  ...over,
});
const pausedWorker = (over: Partial<WorkerRunRead> = {}): WorkerRunRead => ({
  bot_id: "bot-builder",
  bot_name: "Builder",
  worker_thread_id: "wt-builder",
  task_id: "task-1",
  status_label: "Paused",
  turns_used: 20,
  stop_code: "turn_budget",
  policy: finite(),
  plan: [{ text: "Add the focus trap to the settings dialog", status: "in_progress" }],
  progress: { summary: "12 of 20 audit rows written", at: "2026-12-14T11:56:00Z" },
  context_percent: 51,
  cumulative_tokens: BigInt(5_800_000),
  last_activity_at: "2026-12-14T10:43:00Z",
  ...over,
});
describe("Order 5 S2 run state card", () => {
  it("shows the turn-budget paused card with reviewed copy, readings and no Verify claim", () => {
    const onContinue = vi.fn();
    const onStop = vi.fn();
    const onReview = vi.fn();
    render(<RunStateCard policy={finite()} workers={[pausedWorker()]} goalState="active" onContinue={onContinue} onStop={onStop} onReviewChanges={onReview} />);
    const card = screen.getByRole("status", { name: "Task paused at turn budget" });
    expect(card).toHaveAttribute("data-run-state", "turn-limit-paused");
    expect(card).toHaveAttribute("data-execution-policy", "finite");
    expect(card).toHaveTextContent("Paused");
    expect(card).toHaveTextContent("Stopped · turn budget");
    expect(card).toHaveTextContent("Finite · 20 turns");
    expect(card).toHaveTextContent("Builder reached the 20-turn budget for this task.");
    expect(card).toHaveTextContent("Add the focus trap to the settings dialog");
    expect(card).toHaveTextContent("12 of 20 audit rows written · recorded");
    expect(card).toHaveTextContent("20 of 20");
    expect(card).toHaveTextContent("pauses at turn 21");
    expect(card).toHaveTextContent("5,800,000 tokens");
    expect(card).toHaveTextContent("worker session · never parent total");
    expect(card).toHaveTextContent("51%");
    expect(card).toHaveTextContent("No silent re-run. The goal stays Active.");
    expect(card).toHaveTextContent("The saved turn limit (20 turns) is preserved.");
    expect(card).toHaveTextContent("Continue Builder resets this task’s turn counter and gives another 20-turn window explicitly. If it reaches the turn limit again, it pauses for you.");
    expect(card).not.toHaveTextContent(/design-ahead read projection|SessionWorker|turns_used/i);
    expect(screen.queryByText(/Verified on this device/i)).toBeNull();
    expect(screen.queryByText(/Run proof: Verified/i)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Continue Builder" }));
    expect(onContinue).toHaveBeenCalledWith(expect.objectContaining({ bot_id: "bot-builder" }));
    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    expect(onStop).toHaveBeenCalledWith(expect.objectContaining({ bot_id: "bot-builder" }));
    fireEvent.click(screen.getByRole("button", { name: "Review changes" }));
    expect(onReview).toHaveBeenCalled();
  });
  it("shows the Finite fallback alert and fallback paused card with saved policy version", () => {
    const fallback = finite({ saved_policy: { mode: "finite", version: 2 }, fallback: true });
    render(<RunStateCard policy={fallback} workers={[pausedWorker({ policy: fallback })]} goalState="active" />);
    const alert = screen.getByRole("alert");
    expect(alert).toHaveAttribute("data-policy-fallback", "finite");
    expect(alert).toHaveAttribute("data-saved-policy-version", "2");
    expect(alert).toHaveTextContent("Running as Finite fallback");
    expect(alert).toHaveTextContent("This build doesn’t recognize this project’s saved execution policy (version 2). The saved policy is kept. Update Orbyn to use it.");
    expect(alert).toHaveTextContent("Saved policy version 2 is preserved; no control here rewrites it to Finite.");
    expect(screen.getByRole("link", { name: "Open app updates" })).toHaveAttribute("href", expect.stringContaining("#/"));
    const card = screen.getByRole("status", { name: "Task paused at turn budget while running as Finite fallback" });
    expect(card).toHaveAttribute("data-run-state", "turn-limit-paused-fallback");
    expect(card).toHaveAttribute("data-execution-policy", "finite-fallback");
    expect(card).toHaveTextContent("Finite fallback · 20 turns");
    expect(card).toHaveTextContent("Paused at the 20-turn budget while running as Finite fallback.");
    expect(card).toHaveTextContent("Stop and Continue stay usable.");
    expect(card).toHaveTextContent("no automatic replacement attempt is started; the saved policy stays version 2.");
    expect(screen.queryByRole("button", { name: /rewrite.*Finite/i })).toBeNull();
  });
  it("renders nothing for unknown policy and non-budget stops; never fabricates a pause or 20 of 20", () => {
    const { rerender } = render(<RunStateCard policy={null} workers={[{ bot_name: "Builder", stop_code: "stopped" }]} goalState="active" />);
    expect(screen.queryByRole("status")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
    rerender(<RunStateCard policy={finite()} workers={[{ bot_name: "Builder", stop_code: "repeated_failure", turns_used: 20 }]} goalState="active" />);
    expect(screen.queryByRole("status")).toBeNull();
    // Missing turns_used stays Unknown, even at the budget, and no 20 of 20 denominator is invented.
    rerender(<RunStateCard policy={finite()} workers={[pausedWorker({ turns_used: null, progress: null, plan: [], context_percent: null, cumulative_tokens: null, last_activity_at: null })]} goalState="active" />);
    const card = screen.getByRole("status", { name: "Task paused at turn budget" });
    expect(card).toHaveTextContent("Unknown");
    expect(card).not.toHaveTextContent("20 of 20");
    expect(card).not.toHaveTextContent("0%");
    expect(card).not.toHaveTextContent("0 tokens");
  });
  it("does not claim the goal stays Active when the goal is paused or stopped", () => {
    const fallback = finite({ saved_policy: { mode: "finite", version: 2 }, fallback: true });
    render(<RunStateCard policy={fallback} workers={[pausedWorker({ policy: fallback })]} goalState="paused" />);
    expect(screen.getByRole("alert")).toHaveTextContent("Running as Finite fallback");
    expect(screen.queryByRole("status", { name: /Task paused at turn budget/ })).toBeNull();
    expect(screen.queryByText(/goal stays Active/i)).toBeNull();
  });
  it("does not show the paused card for a still-running turn_budget_hit row", () => {
    render(<RunStateCard policy={finite()} workers={[pausedWorker({ group: "running", status_label: "Running · turn budget hit" })]} goalState="active" />);
    expect(screen.queryByRole("status", { name: /Task paused at turn budget/ })).toBeNull();
  });
  it("omits Continue when the worker is not eligible to resume", () => {
    render(<RunStateCard policy={finite()} workers={[pausedWorker({ worker_thread_id: null, task_id: null, attempt_id: null })]} goalState="active" onContinue={() => {}} />);
    expect(screen.queryByRole("button", { name: "Continue Builder" })).toBeNull();
  });
});
  it("shows worker run state without claiming a goal stays Active when no goal state is known", () => {
    const { rerender } = render(<RunStateCard policy={finite()} workers={[pausedWorker()]} goalState={null} />);
    const card = screen.getByRole("status", { name: "Task paused at turn budget" });
    expect(card).toHaveAttribute("data-run-state", "turn-limit-paused");
    expect(screen.queryByText(/goal stays Active/i)).toBeNull();
    expect(card).toHaveTextContent("No silent re-run.");
    rerender(<RunStateCard policy={finite()} workers={[pausedWorker()]} goalState="none" />);
    expect(screen.getByRole("status", { name: "Task paused at turn budget" })).not.toHaveTextContent(/goal stays Active/i);
    rerender(<RunStateCard policy={finite({ saved_policy: { mode: "finite", version: 2 }, fallback: true })} workers={[pausedWorker()]} goalState={null} />);
    expect(screen.getByRole("alert")).toHaveTextContent("Running as Finite fallback");
    expect(screen.getByRole("status", { name: "Task paused at turn budget while running as Finite fallback" })).not.toHaveTextContent(/goal stays Active/i);
    expect(screen.queryByText(/goal stays Active/i)).toBeNull();
  });

  it("renders the paused-at-budget and running Continuous cards on non-goal Team threads", () => {
    const continuousPolicy = finite({ saved_policy: { mode: "continuous", version: 2 }, effective_policy: { mode: "continuous", version: 2 } });
    const view = render(<RunStateCard policy={finite()} workers={[pausedWorker()]} goalState="none" onContinue={() => {}} />);
    const card = screen.getByRole("status", { name: "Task paused at turn budget" });
    expect(card).toHaveTextContent("Builder reached the 20-turn budget for this task.");
    expect(card).not.toHaveTextContent(/goal stays Active/i);
    expect(screen.getByRole("button", { name: "Continue Builder" })).toBeVisible();
    const running: WorkerRunRead = { bot_id: "build", bot_name: "Builder", group: "running", status_label: "Working", turns_used: 24, policy: continuousPolicy };
    view.rerender(<RunStateCard policy={continuousPolicy} workers={[running]} goalState="none" live />);
    expect(screen.getByRole("status", { name: "Continuous run running" })).toBeVisible();
  });
  it("does not promote a pending plan item to Current step", () => {
    render(<RunStateCard policy={finite()} workers={[pausedWorker({ plan: [{ text: "Pending only", status: "pending" }] })]} goalState="active" />);
    const card = screen.getByRole("status", { name: "Task paused at turn budget" });
    expect(card).toHaveTextContent("Current step");
    expect(card).toHaveTextContent("Unknown");
    expect(card).not.toHaveTextContent("Pending only");
  });
  it("omits the paused card cleanly when the budget is unknown instead of rendering an empty wrapper", () => {
    const { container } = render(<RunStateCard policy={null} workers={[pausedWorker({ policy: null, stop_code: "turn_budget" })]} goalState="active" />);
    expect(container.querySelector(".cng-runstate")).toBeNull();
    expect(screen.queryByRole("status", { name: /Task paused at turn budget/ })).toBeNull();
  });
  it("renders the running Continuous card behind the stop confirm with the 6-row grid, measured readings, Turns 24 and Stop/Review changes", () => {
    const onStop = vi.fn();
    const onReview = vi.fn();
    const running: WorkerRunRead = {
      bot_id: "build", bot_name: "Builder", worker_thread_id: "w-build", group: "running", status_label: "Working", turns_used: 24, stop_code: null,
      plan: [{ text: "Write 12 of 20 audit rows", status: "in_progress" }, { text: "Prepare draft", status: "pending" }],
      progress: { summary: "12 of 20 audit rows written", at: "2026-11-08T10:00:00Z" },
      cumulative_tokens: 1234, context_percent: 37, last_activity_at: "2026-11-08T10:05:00Z",
      policy: finite({ saved_policy: { mode: "continuous", version: 2 }, effective_policy: { mode: "continuous", version: 2 } }),
    };
    render(<RunStateCard policy={finite({ saved_policy: { mode: "continuous", version: 2 }, effective_policy: { mode: "continuous", version: 2 } })} workers={[running]} goalState="active" onStop={onStop} onReviewChanges={onReview} />);
    const card = screen.getByRole("status", { name: "Continuous run running" });
    expect(card).toHaveAttribute("data-run-state", "running-continuous");
    expect(card).toHaveAttribute("data-execution-policy", "continuous");
    expect(card).toHaveTextContent("Running · Continuous");
    expect(card).toHaveTextContent("No turn limit");
    expect(card).toHaveTextContent("Stop always available");
    expect(card).toHaveTextContent("Builder is past the 20-turn finite window and still making progress.");
    // Design crew-run-stop-confirm order: Current step, Last durable progress, Turns, Cumulative usage, Context, Last activity.
    expect([...card.querySelectorAll("dt")].map((one) => one.textContent)).toEqual([
      "Current step", "Last durable progress", "Turns", "Cumulative usage", "Context", "Last activity",
    ]);
    expect(card).toHaveTextContent("Write 12 of 20 audit rows");
    expect(card).toHaveTextContent("12 of 20 audit rows written");
    expect(card).toHaveTextContent("recorded");
    expect(card).toHaveTextContent("24");
    expect(card).toHaveTextContent("1,234 tokens");
    expect(card).toHaveTextContent("worker session · never parent total");
    expect(card).toHaveTextContent("37%");
    expect(card).not.toHaveTextContent("Prepared draft");
    expect(card).not.toHaveTextContent("Unknown");
    expect(card).toHaveTextContent("No stop reason is recorded while running. Stop ends the active run; recorded changes, checks and receipts are kept.");
    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    expect(onStop).toHaveBeenCalledWith(expect.objectContaining({ bot_id: "build" }));
    fireEvent.click(screen.getByRole("button", { name: "Review changes" }));
    expect(onReview).toHaveBeenCalled();
    expect(card).not.toHaveTextContent("Paused");
    expect(card).not.toHaveTextContent("Stopped · turn budget");
  });
  it("shows Unknown (never 0) for absent running readings and keeps the 6-row order", () => {
    const continuousPolicy = finite({ saved_policy: { mode: "continuous", version: 2 }, effective_policy: { mode: "continuous", version: 2 } });
    const bare: WorkerRunRead = { bot_id: "build", bot_name: "Builder", group: "running", status_label: "Working", turns_used: 24, policy: continuousPolicy };
    render(<RunStateCard policy={continuousPolicy} workers={[bare]} goalState="active" />);
    const card = screen.getByRole("status", { name: "Continuous run running" });
    expect([...card.querySelectorAll("dt")].map((one) => one.textContent)).toEqual([
      "Current step", "Last durable progress", "Turns", "Cumulative usage", "Context", "Last activity",
    ]);
    const values = [...card.querySelectorAll("dd")].map((one) => one.textContent ?? "");
    expect(values[0]).toBe("Unknown");
    expect(values[1]).toBe("Unknown");
    expect(values[2]).toBe("24");
    expect(values[3]).toContain("Unknown");
    expect(values[4]).toBe("Unknown");
    expect(values[5]).toBe("Unknown");
    expect(card).not.toHaveTextContent("0 tokens");
    expect(card).not.toHaveTextContent("0%");
  });

  it("does not render the Running card before the run is past the finite window or without a live bot", () => {
    const continuousPolicy = finite({ saved_policy: { mode: "continuous", version: 2 }, effective_policy: { mode: "continuous", version: 2 } });
    const early: WorkerRunRead = { bot_id: "build", bot_name: "Builder", group: "running", status_label: "Working", turns_used: 3, policy: continuousPolicy };
    const { container, rerender } = render(<RunStateCard policy={continuousPolicy} workers={[early]} goalState="active" />);
    expect(screen.queryByRole("status", { name: "Continuous run running" })).toBeNull();
    expect(container).not.toHaveTextContent("past the 20-turn finite window");
    rerender(<RunStateCard policy={continuousPolicy} workers={[early]} goalState="active" live={false} />);
    expect(screen.queryByRole("status", { name: "Continuous run running" })).toBeNull();
    const past = { ...early, turns_used: 24 };
    rerender(<RunStateCard policy={continuousPolicy} workers={[past]} goalState="active" live={false} />);
    expect(screen.queryByRole("status", { name: "Continuous run running" })).toBeNull();
    rerender(<RunStateCard policy={continuousPolicy} workers={[past]} goalState="active" live />);
    expect(screen.getByRole("status", { name: "Continuous run running" })).toBeVisible();
  });
  it("passes the a11y audit for fallback, paused and running cards", () => {
    const fallback = finite({ saved_policy: { mode: "finite", version: 2 }, fallback: true });
    const { container, rerender } = render(<RunStateCard policy={fallback} workers={[pausedWorker({ policy: fallback })]} goalState="active" onContinue={() => {}} onStop={() => {}} onReviewChanges={() => {}} />);
    expect(auditA11y(container)).toEqual([]);
    rerender(<RunStateCard policy={finite({ saved_policy: { mode: "continuous", version: 2 }, effective_policy: { mode: "continuous", version: 2 } })} workers={[{ bot_name: "Builder", group: "running", status_label: "Working", turns_used: 24 }]} goalState="active" onStop={() => {}} />);
    expect(auditA11y(container)).toEqual([]);
  });
describe("Order 5 S2 stop confirmation", () => {
  it("shows the reviewed dialog with Keep working focused, then runs only after Stop task", async () => {
    const run = vi.fn(async () => undefined);
    const onClose = vi.fn();
    const request: StopRequest = { name: "Builder", run };
    render(<StopTaskDialog request={request} onClose={onClose} />);
    const dialog = screen.getByRole("dialog", { name: "Stop this task?" });
    expect(dialog).toHaveTextContent("Stop ends the active run; recorded changes, checks and receipts are kept. Queued messages, if any, stay editable.");
    expect(dialog).toHaveTextContent("Keep working is the focused/default action. Stop is always available; Escape or Cancel returns without stopping, and nothing is cancelled before you confirm.");
    expect(dialog).not.toHaveTextContent(/design-ahead|SessionWorker|CrewGoal|read projection/i);
    expect(screen.getByRole("button", { name: "Keep working" })).toHaveFocus();
    expect(screen.getByRole("button", { name: "Stop task" })).toBeVisible();
    expect(run).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Keep working" }));
    expect(run).not.toHaveBeenCalled();
    expect(onClose).toHaveBeenCalledTimes(1);
  });
  it("Escape/Cancel closes without stopping; Stop task runs and closes", async () => {
    const run = vi.fn(async () => undefined);
    const onClose = vi.fn();
    render(<StopTaskDialog request={{ run }} onClose={onClose} />);
    const dialog = screen.getByRole("dialog", { name: "Stop this task?" });
    fireEvent(dialog, new Event("cancel", { cancelable: true }));
    expect(run).not.toHaveBeenCalled();
    expect(onClose).toHaveBeenCalled();
  });
  it("confirms Stop task and closes after the stop resolves, showing an error without closing on failure", async () => {
    const run = vi.fn(async () => undefined);
    const onClose = vi.fn();
    const { rerender } = render(<StopTaskDialog request={{ run }} onClose={onClose} />);
    fireEvent.click(screen.getByRole("button", { name: "Stop task" }));
    expect(run).toHaveBeenCalledTimes(1);
    await vi.waitFor(() => expect(onClose).toHaveBeenCalled());
    rerender(<StopTaskDialog request={null} onClose={onClose} />);
    expect(screen.queryByRole("dialog")).toBeNull();
    const failing = vi.fn(async () => { throw new Error("Stop failed"); });
    const close2 = vi.fn();
    render(<StopTaskDialog request={{ run: failing }} onClose={close2} />);
    fireEvent.click(screen.getByRole("button", { name: "Stop task" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Something went wrong.");
    expect(close2).not.toHaveBeenCalled();
  });
  it("passes the a11y audit for the stop dialog", () => {
    const { container } = render(<StopTaskDialog request={{ run: async () => undefined }} onClose={() => {}} />);
    expect(auditA11y(container)).toEqual([]);
  });
  it("renders nothing without a pending request", () => {
    const { container } = render(<StopTaskDialog request={null} onClose={() => {}} />);
    expect(container).toBeEmptyDOMElement();
  });
});

describe("rendered UI jargon regression (#3794)", () => {
  it("never renders forbidden internal jargon strings across continuity, completion, activity, and proof surfaces", () => {
    const forbidden = [
      "design-ahead read projection",
      "SessionWorker",
      "task_turns_used",
      "not joined in this slice",
      "disjoint; zero counts",
      "live copy",
      "closed cause",
      "bare Stopped",
    ];
    const sw: SessionWorker = {
      bot_id: "build",
      bot_name: "Builder",
      role: "builder",
      group: "waiting",
      status_label: "Paused",
      queue_depth: 0,
      source: "channel",
      worker_thread_id: "w-build",
      turns_used: 20,
      stop_code: "turn_budget",
      policy: finite(),
    };
    const row = buildWorkerRows([sw], [], Date.parse("2026-12-14T10:50:00Z"))[0]!;
    const activityRows = buildActivityRunRows("p-app", [{
      threadId: "t-1",
      policy: finite(),
      goal: { state: "paused", summary: "Paused for review." } as never,
      workers: [sw],
    }]);
    const view = render(
      <div>
        <RunStateCard policy={finite()} workers={[pausedWorker()]} goalState="active" onContinue={() => {}} onStop={() => {}} />
        <StopTaskDialog request={{ name: "Builder", run: async () => undefined }} onClose={() => {}} />
        <StoppedRunCard policy={finite()} stopCode="stopped" />
        <DirectStopNotice threadId="t1" botId="build" statusLabel="Stopped" stopCode="stopped" policy={finite()} />
        <WorkerRunDetail row={row} sessionPolicy={finite()} goalActive onContinue={() => {}} />
        <TodoRunStatus expanded name="Builder" worker={sw} policy={finite()} goalActive onContinue={() => {}} onStop={() => {}} />
        <DelegatedWorkSection view={{ delegated_work: { state: "work_remaining", running_workers: 1 } }} />
        <ActivityRunRows rows={activityRows} projectId="p-app" />
        <RunProofDetail detail={taskDetail()} run={runPage()} taskId="task-redirect" currentHead={taskDetail().row.id} briefDigest="2a9c1b2c" />
      </div>,
    );
    const text = view.container.textContent ?? "";
    for (const phrase of forbidden) {
      expect(text).not.toContain(phrase);
    }
  });
});
