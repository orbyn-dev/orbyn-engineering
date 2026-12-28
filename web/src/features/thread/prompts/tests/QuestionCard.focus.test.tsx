import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import type { QuestionRequest } from "../../../../api/types";
import { installMockFetch } from "../../../../test-support";
import { wire } from "../../../../wire.test-support";
import { QuestionCard } from "../QuestionCard";

const baseAsk: QuestionRequest = {
  id: "request/1",
  thread_id: "t",
  run_id: "r",
  state: "pending",
  answers: null,
  attachments: null,
  decided_by: null,
  decided_at: null,
  created_at: "",
  questions: [
    {
      id: "choice",
      header: "Choice",
      question: "Pick a path.",
      options: [{ label: "A", description: "First" }, { label: "B", description: "Second" }],
      multi_select: false,
      allow_other: false,
      secret: false,
    },
    { id: "followup", header: "", question: "First follow-up?", options: [], multi_select: false, allow_other: true, secret: false },
  ],
};

let mock: MockApi;
const settled = () => wire().filter((call) => call.method === "POST" && call.path.startsWith("/api/questions/"));

beforeEach(() => {
  mock = installMockFetch();
});

afterEach(() => vi.unstubAllGlobals());

it("UX-514: announces replacement, focuses non-editable heading when focus dropped, blocks stray typing, and preserves outside focus", async () => {
  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
  const user = userEvent.setup();
  try {
    mock.questions.ask(structuredClone(baseAsk));
    render(
      <div>
        <button type="button">Outside composer</button>
        <QuestionCard threadId="t" waiting />
      </div>,
    );
    const input = await screen.findByRole("textbox", { name: "First follow-up?" });
    await user.type(input, "In-progress draft");
    expect(input).toHaveFocus();

    // Replacement while typing inside the card: focus moves to the non-editable heading (not the new textbox).
    mock.questions.reset();
    mock.questions.ask({
      ...structuredClone(baseAsk),
      id: "request/2",
      questions: [baseAsk.questions[0]!, { ...baseAsk.questions[1]!, question: "Second follow-up?" }],
    });
    await act(async () => { await vi.advanceTimersByTimeAsync(1500); });
    const nextInput = await screen.findByRole("textbox", { name: "Second follow-up?" });
    expect(nextInput).toHaveValue("");
    expect(nextInput).not.toHaveFocus();
    const heading = document.querySelector<HTMLElement>("[data-question-heading]");
    expect(heading).toHaveFocus();
    expect(screen.getByRole("status")).toHaveTextContent(/New question from the agent/);

    // Continuing keystrokes on the heading must neither enter text nor accidentally pick an option.
    await user.keyboard("a1{Enter}");
    expect(nextInput).toHaveValue("");
    expect(screen.getByRole("button", { name: /A\s*First/ })).toHaveAttribute("aria-pressed", "false");
    expect(settled()).toEqual([]);

    // Deliberate focus outside the card is preserved across a subsequent replacement.
    const outside = screen.getByRole("button", { name: "Outside composer" });
    outside.focus();
    expect(outside).toHaveFocus();
    mock.questions.reset();
    mock.questions.ask({
      ...structuredClone(baseAsk),
      id: "request/3",
      questions: [baseAsk.questions[0]!, { ...baseAsk.questions[1]!, question: "Third follow-up?" }],
    });
    await act(async () => { await vi.advanceTimersByTimeAsync(1500); });
    expect(await screen.findByRole("textbox", { name: "Third follow-up?" })).toHaveValue("");
    expect(outside).toHaveFocus();
  } finally {
    vi.useRealTimers();
  }
});

it("UX-514: advancing to a queued question via Submit or Dismiss focuses its heading without announcing draft loss", async () => {
  const user = userEvent.setup();
  mock.questions.ask(structuredClone(baseAsk));
  mock.questions.ask({
    ...structuredClone(baseAsk),
    id: "request/2",
    questions: [baseAsk.questions[0]!, { ...baseAsk.questions[1]!, question: "Second queued?" }],
  });
  mock.questions.ask({
    ...structuredClone(baseAsk),
    id: "request/3",
    questions: [baseAsk.questions[0]!, { ...baseAsk.questions[1]!, question: "Third queued?" }],
  });

  render(<QuestionCard threadId="t" waiting />);
  await user.click(await screen.findByRole("button", { name: /A\s*First/ }));
  await user.type(screen.getByRole("textbox", { name: "First follow-up?" }), "Answered");
  await user.click(screen.getByRole("button", { name: "Submit answers" }));

  expect(await screen.findByRole("textbox", { name: "Second queued?" })).toHaveValue("");
  expect(document.querySelector<HTMLElement>("[data-question-heading]")).toHaveFocus();
  expect(screen.getByRole("status")).toHaveTextContent("");

  await user.click(screen.getByRole("button", { name: "Dismiss" }));
  expect(await screen.findByRole("textbox", { name: "Third queued?" })).toHaveValue("");
  expect(document.querySelector<HTMLElement>("[data-question-heading]")).toHaveFocus();
  expect(screen.getByRole("status")).toHaveTextContent("");
});
