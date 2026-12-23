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

const continuous = (over: Partial<CrewPolicyRead> = {}): CrewPolicyRead => ({
  saved_policy: { mode: "continuous", version: 1 },
  effective_policy: { mode: "continuous", version: 1 },
  fallback: false,
  turn_budget: 20,
  chief_wake_ceiling: 20,
  ...over,
});

describe("RunStateCard (continuous-only)", () => {
  it("renders the running Continuous card with measured readings and zero Finite strings", () => {
    const onStop = vi.fn();
    const onReview = vi.fn();
    const running: WorkerRunRead = {
      bot_id: "build",
      bot_name: "Builder",
      worker_thread_id: "w-build",
      group: "running",
      status_label: "Working",
      turns_used: 24,
      stop_code: null,
      plan: [{ text: "Write 12 of 20 audit rows", status: "in_progress" }, { text: "Prepare draft", status: "pending" }],
      progress: { summary: "12 of 20 audit rows written", at: "2026-11-08T10:00:00Z" },
      cumulative_tokens: 1234,
      context_percent: 37,
      last_activity_at: "2026-11-08T10:05:00Z",
      policy: continuous(),
    };
    const { container } = render(
      <RunStateCard policy={continuous()} workers={[running]} goalState="active" onStop={onStop} onReviewChanges={onReview} />,
    );
    const card = screen.getByRole("status", { name: "Continuous run running" });
    expect(card).toHaveAttribute("data-run-state", "running-continuous");
    expect(card).toHaveAttribute("data-execution-policy", "continuous");
    expect(card).toHaveTextContent("Running · Continuous");
    expect(card).toHaveTextContent("No turn limit");
    expect(card).toHaveTextContent("Stop always available");
    expect(card).toHaveTextContent("Builder is running continuously and making progress.");
    expect(card.textContent).not.toMatch(/\bFinite\b/i);
    expect([...card.querySelectorAll("dt")].map((one) => one.textContent)).toEqual([
      "Current step", "Last durable progress", "Turns", "Cumulative usage", "Context", "Last activity",
    ]);
    expect(card).toHaveTextContent("Write 12 of 20 audit rows");
    expect(card).toHaveTextContent("12 of 20 audit rows written");
    expect(card).toHaveTextContent("24");
    expect(card).toHaveTextContent("1,234 tokens");
    expect(card).toHaveTextContent("37%");
    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    expect(onStop).toHaveBeenCalledWith(expect.objectContaining({ bot_id: "build" }));
    fireEvent.click(screen.getByRole("button", { name: "Review changes" }));
    expect(onReview).toHaveBeenCalled();
    expect(auditA11y(container)).toEqual([]);
  });

  it("shows Unknown (never 0) for absent running readings and omits card when not live, early, or goal closed", () => {
    const bare: WorkerRunRead = { bot_id: "build", bot_name: "Builder", group: "running", status_label: "Working", turns_used: 24, policy: continuous() };
    const { rerender } = render(<RunStateCard policy={continuous()} workers={[bare]} goalState="active" />);
    const card = screen.getByRole("status", { name: "Continuous run running" });
    const values = [...card.querySelectorAll("dd")].map((one) => one.textContent ?? "");
    expect(values[0]).toBe("Unknown");
    expect(values[1]).toBe("Unknown");
    expect(values[2]).toBe("24");
    expect(values[3]).toContain("Unknown");
    expect(values[4]).toBe("Unknown");
    expect(values[5]).toBe("Unknown");
    expect(card).not.toHaveTextContent("0 tokens");
    expect(card).not.toHaveTextContent("0%");

    rerender(<RunStateCard policy={continuous()} workers={[{ ...bare, turns_used: 3 }]} goalState="active" live />);
    expect(screen.queryByRole("status")).toBeNull();
    rerender(<RunStateCard policy={continuous()} workers={[bare]} goalState="active" live={false} />);
    expect(screen.queryByRole("status")).toBeNull();
    rerender(<RunStateCard policy={continuous()} workers={[bare]} goalState="paused" live />);
    expect(screen.queryByRole("status")).toBeNull();
    rerender(<RunStateCard policy={null} workers={[bare]} goalState="active" live />);
    expect(screen.queryByRole("status")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("never renders finite-fallback alerts or turn-limit-paused cards", () => {
    const legacyFallback = continuous({ fallback: true });
    render(<RunStateCard policy={legacyFallback} workers={[{ bot_name: "Builder", group: "waiting", status_label: "Paused", turns_used: 20 }]} goalState="active" />);
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByRole("status")).toBeNull();
  });
});

describe("Stop confirmation dialog", () => {
  it("shows the reviewed dialog with Keep working focused, then runs only after Stop task", async () => {
    const run = vi.fn(async () => undefined);
    const onClose = vi.fn();
    const request: StopRequest = { name: "Builder", run };
    render(<StopTaskDialog request={request} onClose={onClose} />);
    const dialog = screen.getByRole("dialog", { name: "Stop this task?" });
    expect(dialog).toHaveTextContent("Stop ends the active run; recorded changes, checks and receipts are kept.");
    expect(screen.getByRole("button", { name: "Keep working" })).toHaveFocus();
    fireEvent.click(screen.getByRole("button", { name: "Keep working" }));
    expect(run).not.toHaveBeenCalled();
    expect(onClose).toHaveBeenCalledTimes(1);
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
});

describe("rendered UI jargon & Finite regression", () => {
  it("never renders Finite or forbidden internal jargon strings across continuity, completion, activity, and proof surfaces", () => {
    const forbidden = [
      "Finite",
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
      status_label: "Stopped",
      queue_depth: 0,
      source: "channel",
      worker_thread_id: "w-build",
      turns_used: 24,
      stop_code: "stopped",
      policy: continuous(),
    };
    const row = buildWorkerRows([sw], [], Date.parse("2026-12-14T10:50:00Z"))[0]!;
    const activityRows = buildActivityRunRows("p-app", [{
      threadId: "t-1",
      policy: continuous(),
      goal: { state: "paused", summary: "Paused for review." } as never,
      workers: [sw],
    }]);
    const view = render(
      <div>
        <RunStateCard policy={continuous()} workers={[{ bot_id: "build", bot_name: "Builder", group: "running", status_label: "Working", turns_used: 24 }]} goalState="active" onStop={() => {}} />
        <StopTaskDialog request={{ name: "Builder", run: async () => undefined }} onClose={() => {}} />
        <StoppedRunCard policy={continuous()} stopCode="stopped" />
        <DirectStopNotice threadId="t1" botId="build" statusLabel="Stopped" stopCode="stopped" policy={continuous()} />
        <WorkerRunDetail row={row} sessionPolicy={continuous()} goalActive onContinue={() => {}} />
        <TodoRunStatus expanded name="Builder" worker={sw} policy={continuous()} goalActive onContinue={() => {}} onStop={() => {}} />
        <DelegatedWorkSection view={{ delegated_work: { state: "work_remaining", running_workers: 1 } }} />
        <ActivityRunRows rows={activityRows} />
        <RunProofDetail detail={taskDetail()} run={runPage()} taskId="task-redirect" currentHead={taskDetail().row.id} briefDigest="2a9c1b2c" />
      </div>,
    );
    const text = view.container.textContent ?? "";
    for (const phrase of forbidden) {
      expect(text).not.toContain(phrase);
    }
  });
});
