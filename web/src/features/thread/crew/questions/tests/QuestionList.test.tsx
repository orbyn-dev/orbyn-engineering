import { fireEvent, render, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { SessionQuestion } from "../../../../../generated/SessionQuestion";
import { QuestionList } from "../QuestionList";
import { questionOutlineOf } from "../questionOutline";

const at = (hour: number, minute: number, second = 0) => new Date(2026, 11, 16, hour, minute, second).toISOString();
const prompt = (over: Record<string, unknown> = {}) => ({
  header: "Command approval", question: "Run cargo test in the worktree?", options: ["Allow once", "Deny"],
  multi_select: false, allow_other: false, secret: false, ...over,
});
const question = (over: Partial<SessionQuestion> = {}): SessionQuestion => ({
  id: "q-1", thread_id: "w-build", worker_thread_id: "w-build", task_id: "T-controls", state: "pending",
  asked_at: at(10, 10), decided_at: null, answer_option_labels: [], prompts: [prompt()], ...over,
});

describe("QuestionList", () => {
  it("draws pending, answered, dismissed and expired markers with asked/decided times and flags", () => {
    const outline = questionOutlineOf([
      question({ id: "q-pending" }),
      question({
        id: "q-answered", state: "answered", decided_at: at(10, 20), answer_option_labels: ["Allow once"],
        prompts: [prompt({ multi_select: true, allow_other: true })],
      }),
      question({ id: "q-secret", state: "answered", decided_at: at(10, 25), answer_option_labels: [], prompts: [prompt({ header: "Sign-in", question: "Enter the passcode", options: [], secret: true })] }),
      question({ id: "q-nodate", state: "answered", decided_at: null, answer_option_labels: [] }),
      question({ id: "q-dismissed", state: "dismissed", decided_at: at(10, 30), answer_option_labels: [] }),
      question({ id: "q-expired", state: "expired", decided_at: at(10, 35), answer_option_labels: [] }),
    ]);
    render(<QuestionList outline={outline} />);
    const items = Array.from(screen.getByRole("list", { name: "Questions" }).children) as HTMLElement[];
    expect(items).toHaveLength(6);
    expect(within(items[0]!).getByText("Pending")).toBeInTheDocument();
    expect(items[0]).toHaveTextContent("Asked 10:10");
    expect(items[0]).not.toHaveTextContent("Decided");
    expect(within(items[0]!).getByText("Awaiting answer.")).toBeInTheDocument();
    expect(within(items[1]!).getByText("Answered")).toBeInTheDocument();
    expect(items[1]).toHaveTextContent("Decided 10:20");
    expect(items[1]).toHaveTextContent("Multi-select");
    expect(items[1]).toHaveTextContent("Other allowed");
    expect(within(items[1]!).getByText("Recorded choice: Allow once.")).toBeInTheDocument();
    expect(items[1]).toHaveTextContent("typed free text is never shown");
    expect(within(items[2]!).getByText("Secret · answer never shown")).toBeInTheDocument();
    expect(items[2]).toHaveTextContent("No answer value or choice is surfaced for this secret prompt.");
    expect(within(items[2]!).getByText("Answered · secret prompt; the answer value is masked and never shown.")).toBeInTheDocument();
    expect(items[3]).toHaveTextContent("Decided Unknown");
    expect(within(items[4]!).getByText("Dismissed")).toBeInTheDocument();
    expect(within(items[4]!).getByText("Dismissed without a recorded answer.")).toBeInTheDocument();
    expect(within(items[5]!).getByText("Expired")).toBeInTheDocument();
    expect(within(items[5]!).getByText("Expired without a recorded answer.")).toBeInTheDocument();
    expect(screen.getByText("6 · 1 pending · 3 answered · 2 closed")).toBeInTheDocument();
    expect(screen.getByText(/Recorded engine question requests only/)).toBeInTheDocument();
  });

  it("links a row to the in-view worker and task, and leaves unknown targets as plain metadata", () => {
    const onOpenBot = vi.fn();
    const onOpenTask = vi.fn();
    const outline = questionOutlineOf([
      question({ id: "q-linked" }),
      question({ id: "q-unknown", worker_thread_id: "w-ghost", task_id: "T-ghost" }),
      question({ id: "q-own", worker_thread_id: null, thread_id: "lead", task_id: null }),
    ]);
    render(
      <QuestionList
        outline={outline}
        resolveWorker={(id) => (id === "w-build" ? { botId: "build", name: "U2" } : null)}
        onOpenBot={onOpenBot}
        taskExists={(id) => id === "T-controls"}
        onOpenTask={onOpenTask}
      />,
    );
    const items = Array.from(screen.getByRole("list", { name: "Questions" }).children) as HTMLElement[];
    expect(within(items[0]!).getByRole("button", { name: "Worker U2" })).toBeInTheDocument();
    expect(within(items[0]!).getByRole("button", { name: "Task T-controls" })).toBeInTheDocument();
    fireEvent.click(within(items[0]!).getByRole("button", { name: "Worker U2" }));
    fireEvent.click(within(items[0]!).getByRole("button", { name: "Task T-controls" }));
    expect(onOpenBot).toHaveBeenCalledWith("build");
    expect(onOpenTask).toHaveBeenCalledWith("T-controls");

    // Unknown links stay plain text, never dead buttons.
    expect(within(items[1]!).getByText("Worker thread w-ghost")).toBeInTheDocument();
    expect(within(items[1]!).getByText("Task T-ghost")).toBeInTheDocument();
    expect(within(items[1]!).queryByRole("button")).toBeNull();
    // A selected-thread row says so; no worker link is invented.
    expect(within(items[2]!).getByText("Selected thread")).toBeInTheDocument();
    expect(within(items[2]!).queryByRole("button")).toBeNull();
    expect(within(items[2]!).queryByText(/Worker thread/)).toBeNull();
  });

  it("keeps unknown distinct from none and explains the scope honestly", () => {
    const { rerender } = render(<QuestionList outline={questionOutlineOf(undefined)} scope="worker" />);
    expect(screen.getByText("Questions unavailable.")).toBeInTheDocument();
    expect(screen.getByText(/A missing row is never treated as no question/)).toBeInTheDocument();

    rerender(<QuestionList outline={questionOutlineOf([])} scope="worker" />);
    expect(screen.getByText("No recorded engine questions")).toBeInTheDocument();
    expect(screen.getByText(/none are attributed to this worker by guessing/)).toBeInTheDocument();
    expect(screen.queryByRole("list", { name: "Worker questions" })).toBeNull();

    rerender(<QuestionList outline={questionOutlineOf([])} scope="thread" />);
    expect(screen.getByText(/this thread or its workers/)).toBeInTheDocument();
    expect(screen.queryByText(/none are attributed to this worker/)).toBeNull();
  });

  it("never renders answer text that was not recorded and keeps secret prompts answer-free", () => {
    const outline = questionOutlineOf([
      question({
        id: "q-secret", state: "answered", decided_at: at(10, 20), answer_option_labels: [],
        prompts: [prompt({ header: "Sign-in", question: "Enter the staging passcode", options: ["Use device code"], secret: true })],
      }),
    ]);
    render(<QuestionList outline={outline} scope="worker" showSummary={false} />);
    expect(screen.queryByText("6 · 1 pending · 3 answered · 2 closed")).toBeNull();
    expect(screen.getByRole("list", { name: "Worker questions" })).toBeInTheDocument();
    // Advertised options stay visible; no answer value or chosen label is shown for the secret prompt.
    expect(screen.getByText("Use device code")).toBeInTheDocument();
    expect(screen.getByText("Answered · secret prompt; the answer value is masked and never shown.")).toBeInTheDocument();
    expect(screen.queryByText(/Recorded choice/)).toBeNull();
    expect(screen.queryByText("staging passcode answer")).toBeNull();
  });
});
