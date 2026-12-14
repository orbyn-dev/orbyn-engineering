import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import type { NeedsYouItem } from "../../../generated/NeedsYouItem";
import type { QuestionRequest, Thread } from "../../../api/types";
import { installMockFetch } from "../../../test-support";
import { wire } from "../../../wire.test-support";
import { HIDDEN_QUESTION, QuestionCard } from "./QuestionCard";
import { SubagentBar } from "./SubagentBar";

/** A crew worker's thread: its own bar stands where the question card draws while the worker waits on the person. */
const worker: Thread = {
  id: "worker-thread",
  project_id: "p",
  title: "Tighten the redirect allow-list",
  engine: "claude",
  model: "Sonnet 5.5",
  effort: "medium",
  cwd: "/fixture",
  worktree: null,
  skill_profile: null,
  scratch: false,
  active_run: null,
  last_run_state: "running",
  created_at: "",
  updated_at: "",
  lifecycle: { pinned_at: null, archived_at: null, settled_at: null, snoozed_until: null, unread: false, auto_settle: null,
    position: 0, parent_thread_id: "lead", relation: "subagent", permission_mode: "supervised" },
} as unknown as Thread;

const asked = (id: string, text: string, extra: Partial<QuestionRequest["questions"][number]> = {}): QuestionRequest => ({
  id,
  thread_id: worker.id,
  run_id: "r",
  state: "pending",
  answers: null,
  attachments: null,
  decided_by: null,
  decided_at: null,
  created_at: "",
  questions: [{ id: text, header: "", question: text, multi_select: false, allow_other: true, secret: false,
    options: [{ label: "next", description: "The query parameter login already reads" }, { label: "returnTo", description: "The one the new deep links set" }], ...extra }],
});

const item = (over: Partial<NeedsYouItem> = {}): NeedsYouItem => ({
  id: "task-7f3a", kind: "task_needs_person", project_id: "p", crew_id: "lead", since: "2026-12-06T10:00:00Z", dismissible: false,
  reason: null, name: null, engine: null, model: null, task_kind: null, question: null, question_hidden: false, checks_undecided: null,
  thread_id: worker.id, ...over,
} as NeedsYouItem);

let mock: MockApi;
let field: NeedsYouItem[] | "missing" | "broken";
const base = (): typeof fetch => globalThis.fetch;

beforeEach(() => {
  mock = installMockFetch();
  field = [];
  const inner = base();
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
    if (typeof input === "string" && input.startsWith("/api/crew/needs-you") && (init?.method ?? "GET") === "GET") {
      if (field === "missing") return new Response(JSON.stringify({ code: "not_found", message: "route" }), { status: 404, headers: { "content-type": "application/json" } });
      if (field === "broken") return new Response(JSON.stringify({ code: "internal", message: "Something went wrong." }), { status: 500, headers: { "content-type": "application/json" } });
      return new Response(JSON.stringify({ items: field, count: field.length }), { status: 200, headers: { "content-type": "application/json" } });
    }
    return inner(input, init);
  }));
});
afterEach(() => vi.unstubAllGlobals());

const slot = (waiting = true) => render(<QuestionCard threadId={worker.id} waiting={waiting} worker={{ bar: <SubagentBar thread={worker} /> }} />);
/** The visible line of text; the question's legend repeats it for screen readers only. */
const line = (text: string) => screen.findAllByText(text).then((found) => found.find((element) => element.tagName === "P")!);
const settled = () => wire().filter((call) => call.method === "POST" && call.path.startsWith("/api/questions/"));

it("shows the read-only bar while the worker asks nothing", async () => {
  slot(false);
  expect(await screen.findByText("Runs on its own")).toBeVisible();
  expect(screen.queryByRole("region", { name: "Question from the agent" })).toBeNull();
});

it("shows the question card in place of the bar while the worker waits, with the choices and a free-text answer", async () => {
  mock.questions.ask(asked("q1", "Which target wins when both next and returnTo are set?"));
  slot();
  const card = await screen.findByRole("region", { name: "Question from the agent" });
  expect(within(card).getByText("The agent asks")).toBeVisible();
  expect(await line("Which target wins when both next and returnTo are set?")).toBeVisible();
  expect([...card.querySelectorAll("button[data-option]")].map((button) => button.textContent)).toEqual([
    "1nextThe query parameter login already reads",
    "2returnToThe one the new deep links set",
  ]);
  expect(within(card).getByRole("textbox")).toHaveAttribute("placeholder", "Other answer");
  expect(within(card).getByText("Attach a file")).toBeVisible();
  expect(screen.queryByText("Runs on its own")).toBeNull();
});

it("answers a worker's question with an option and brings the bar back once it is answered", async () => {
  const user = userEvent.setup();
  mock.questions.ask(asked("q1", "Which target wins?"));
  slot();
  await user.click(await screen.findByRole("button", { name: /returnTo/ }));
  await user.click(screen.getByRole("button", { name: "Submit answers" }));
  expect(settled()).toEqual([{ method: "POST", path: "/api/questions/q1/answer", body: { answers: { "Which target wins?": ["returnTo"] } } }]);
  expect(await screen.findByText("Runs on its own")).toBeVisible();
  expect(screen.queryByRole("region", { name: "Question from the agent" })).toBeNull();
});

it("answers a worker's question with typed text", async () => {
  const user = userEvent.setup();
  mock.questions.ask(asked("q1", "Which target wins?"));
  slot();
  await user.type(await screen.findByRole("textbox"), "  Both, next first  ");
  await user.click(screen.getByRole("button", { name: "Submit answers" }));
  expect(settled()[0]?.body).toEqual({ answers: { "Which target wins?": ["Both, next first"] } });
  expect(await screen.findByText("Runs on its own")).toBeVisible();
});

it("brings the bar back when the worker's question is dismissed", async () => {
  const user = userEvent.setup();
  mock.questions.ask(asked("q1", "Which target wins?"));
  slot();
  await user.click(await screen.findByRole("button", { name: "Dismiss" }));
  expect(settled()).toEqual([{ method: "POST", path: "/api/questions/q1/dismiss", body: undefined }]);
  expect(await screen.findByText("Runs on its own")).toBeVisible();
});

it("brings the bar back when the service clears the question without the person", async () => {
  mock.questions.ask(asked("q1", "Which target wins?"));
  slot();
  await screen.findByRole("region", { name: "Question from the agent" });
  mock.questions.all.splice(0);
  expect(await screen.findByText("Runs on its own", undefined, { timeout: 4000 })).toBeVisible();
  expect(screen.queryByRole("region", { name: "Question from the agent" })).toBeNull();
}, 8000);

it("draws a worker's question as plain text, never as markup", async () => {
  const hostile = "<img src=x onerror=alert(1)> and **bold** text [x](javascript:alert(1))";
  mock.questions.ask(asked("q1", hostile));
  const { container } = slot();
  await screen.findByRole("region", { name: "Question from the agent" });
  expect(await line(hostile)).toBeVisible();
  expect(container.querySelector("img, a, script, p strong, p em, p code")).toBeNull();
});

it("says how many more questions wait, and brings the next one in after the first is answered", async () => {
  const user = userEvent.setup();
  mock.questions.ask(asked("q1", "First?"));
  mock.questions.ask(asked("q2", "Second?"));
  mock.questions.ask(asked("q3", "Third?"));
  slot();
  const card = await screen.findByRole("region", { name: "Question from the agent" });
  expect(card).toHaveTextContent("The agent asks first (and 2 more)");
  expect(await line("First?")).toBeVisible();
  await user.click(within(card).getByRole("button", { name: /returnTo/ }));
  await user.click(within(card).getByRole("button", { name: "Submit answers" }));
  await waitFor(() => expect(screen.getByRole("region", { name: "Question from the agent" })).toHaveTextContent("The agent asks first (and 1 more)"));
  expect(await line("Second?")).toBeVisible();
});

it("says no count for a single question", async () => {
  mock.questions.ask(asked("q1", "Only one?"));
  slot();
  const card = await screen.findByRole("region", { name: "Question from the agent" });
  expect(card).not.toHaveTextContent("more");
});

const secret = "Is it fine to use ghp_a1B2c3D4e5a1B2c3D4e5a1B2c3D4e5a1B2c3D4e5 for the deploy?";

it("shows one line instead of a hidden question, with no choices, no attach and a masked answer box", async () => {
  const user = userEvent.setup();
  field = [item({ question_hidden: true })];
  mock.questions.ask(asked("q1", secret));
  slot();
  const card = await screen.findByRole("region", { name: "Question from the agent" });
  expect(await line(HIDDEN_QUESTION)).toBeVisible();
  expect(HIDDEN_QUESTION).toBe("Hidden: it looked like a key or a token.");
  expect(card.textContent).not.toContain("ghp_");
  expect(card.textContent).not.toContain("deploy");
  expect(card.querySelector("button[data-option]")).toBeNull();
  expect(within(card).queryByText("Attach a file")).toBeNull();
  const box = within(card).getByLabelText(HIDDEN_QUESTION);
  expect(box).toHaveAttribute("type", "password");
  expect(box).toHaveAttribute("placeholder", "Answer, not stored");
  await user.type(box, "typed secret");
  await user.click(within(card).getByRole("button", { name: "Submit answers" }));
  expect(settled()[0]?.body).toEqual({ answers: { [secret]: ["typed secret"] } });
});

it("never draws the text of a question it could not check for a secret", async () => {
  field = "broken";
  mock.questions.ask(asked("q1", secret));
  slot();
  const card = await screen.findByRole("region", { name: "Question from the agent" });
  expect(await line(HIDDEN_QUESTION)).toBeVisible();
  expect(card.textContent).not.toContain("ghp_");
});

it("draws the question when the service has no Crew field to check, and ignores another thread's hidden item", async () => {
  field = "missing";
  mock.questions.ask(asked("q1", "Which target wins?"));
  const view = slot();
  expect(await line("Which target wins?")).toBeVisible();
  view.unmount();
  field = [item({ question_hidden: true, thread_id: "someone-else" })];
  slot();
  expect(await line("Which target wins?")).toBeVisible();
});

it("keeps the bar, not the raw text, until the service has said whether the question is hidden", async () => {
  let release: () => void = () => undefined;
  const gate = new Promise<void>((resolve) => { release = resolve; });
  const inner = base();
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
    if (typeof input === "string" && input.startsWith("/api/crew/needs-you")) {
      await gate;
      return new Response(JSON.stringify({ items: [item({ question_hidden: true })], count: 1 }), { status: 200, headers: { "content-type": "application/json" } });
    }
    return inner(input, init);
  }));
  mock.questions.ask(asked("q1", secret));
  slot();
  await screen.findByText("Runs on its own");
  expect(document.body.textContent).not.toContain("ghp_");
  release();
  expect(await line(HIDDEN_QUESTION)).toBeVisible();
  expect(document.body.textContent).not.toContain("ghp_");
});

it("keeps the ordinary thread's card as it was: Markdown text, no bar and no count", async () => {
  mock.questions.ask(asked("q1", "Choose **one**."));
  render(<QuestionCard threadId={worker.id} waiting />);
  const card = await screen.findByRole("region", { name: "Question from the agent" });
  expect(within(card).getByText("one").tagName).toBe("STRONG");
  expect(card).not.toHaveTextContent("more");
});
