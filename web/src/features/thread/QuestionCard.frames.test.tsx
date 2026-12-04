import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../mock/api";
import type { QuestionRequest } from "../../api/types";
import { installMockFetch } from "../../test-support";
import { QuestionCard } from "./QuestionCard";

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
});
afterEach(() => vi.unstubAllGlobals());

const ask: QuestionRequest = {
  id: "frame-question-1",
  thread_id: "frame-question-thread",
  run_id: "r",
  state: "pending",
  answers: null,
  attachments: null,
  decided_by: null,
  decided_at: null,
  created_at: "",
  questions: [
    {
      id: "landing",
      header: "Landing page",
      question: "Where should people land when next points outside the app?",
      options: [{ label: "The home page, /", description: "" }, { label: "The page they were on before signing in", description: "" }],
      multi_select: false,
      allow_other: true,
      secret: false,
    },
  ],
};

it("question: draws The agent asks, numbered choices, Other answer, Attach a file, Dismiss and a Submit answers that waits for an answer", async () => {
  const user = userEvent.setup();
  mock.questions.ask(ask);
  render(<QuestionCard threadId="frame-question-thread" waiting />);
  const card = await screen.findByRole("region", { name: "Question from the agent" });
  expect(within(card).getByText("The agent asks")).toBeInTheDocument();
  expect(within(card).getByText("Where should people land when next points outside the app?")).toBeInTheDocument();
  const choices = [...card.querySelectorAll<HTMLButtonElement>("button[data-option]")];
  expect(choices.map((choice) => choice.getAttribute("data-option"))).toEqual(["1", "2"]);
  expect(choices[0]).toHaveTextContent(/^1\s*The home page, \/$/);
  expect(choices[1]).toHaveTextContent(/^2\s*The page they were on before signing in$/);
  expect(within(card).getByRole("textbox", { name: ask.questions[0]!.question })).toHaveAttribute("placeholder", "Other answer");
  expect(within(card).getByText("Attach a file")).toBeInTheDocument();
  expect(within(card).getByRole("button", { name: "Dismiss" })).toBeEnabled();
  const submit = within(card).getByRole("button", { name: "Submit answers" });
  expect(submit).toBeDisabled();
  card.focus();
  await user.keyboard("2");
  expect(choices[1]).toHaveAttribute("aria-pressed", "true");
  expect(submit).toBeEnabled();
});
