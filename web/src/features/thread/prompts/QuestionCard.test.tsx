import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { installMockFetch } from "../../../test-support";
import { wire } from "../../../wire.test-support";
import type { QuestionRequest, Thread } from "../../../api/types";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { QuestionCard } from "./QuestionCard";

const prose = "### Approach\n\nUse **small** steps and `checks`.\n\n- First\n- Next\n\n```ts\nconst safe = true;\n```\n\n<script>unsafe()</script>";
const baseAsk: QuestionRequest = { id: "request/1", thread_id: "t", run_id: "r", state: "pending", answers: null,
  attachments: null, decided_by: null, decided_at: null, created_at: "", questions: [
    { id: "choice", header: "Choice", question: prose, options: [{ label: "A", description: "First" }, { label: "B", description: "Second" }],
      multi_select: false, allow_other: false, secret: false },
    { id: "followup", header: "", question: "Choose **follow-up**.", options: [], multi_select: false, allow_other: true, secret: false },
  ] };
let ask: QuestionRequest;
let mock: MockApi;
/** What the page sent to settle a question, as the service received it. */
const settled = () => wire().filter((call) => call.method === "POST" && call.path.startsWith("/api/questions/"));
/** Shows the question the agent asked, as the service holds it, in front of the thread. */
const renderCard = () => {
  mock.questions.ask(ask);
  return render(<QuestionCard threadId="t" waiting />);
};
/** The service refuses the next answer. */
const refuseAnswer = () => mock.fail("/api/questions/", 1, 400, "invalid_input", "Answer every question.");
beforeEach(() => {
  ask = structuredClone(baseAsk);
  mock = installMockFetch();
});
afterEach(() => vi.unstubAllGlobals());

it("renders prose as Markdown, including headerless questions, and preserves answer identity/order", async () => {
  const user = userEvent.setup();
  const { container } = renderCard();
  expect(await screen.findByRole("heading", { name: "Approach" })).toBeVisible();
  const choice = screen.getByRole("group", { name: "Choice" });
  expect(within(choice).getByText("small").tagName).toBe("STRONG");
  expect(within(choice).getByRole("list").children).toHaveLength(2);
  expect(container.querySelector("pre code")).toHaveTextContent("const safe = true;");
  expect(container.querySelector("script")).toBeNull();
  expect(container).toHaveTextContent("<script>unsafe()</script>");
  expect(screen.getByText("follow-up").tagName).toBe("STRONG");
  expect([...container.querySelectorAll("fieldset")].map((element) => element.querySelector("legend")?.textContent))
    .toEqual(["Choice", "Choose **follow-up**."]);
  await user.click(within(choice).getByRole("button", { name: /A\s*First/ }));
  await user.click(within(choice).getByRole("button", { name: /B\s*Second/ }));
  const input = screen.getByRole("textbox", { name: "Choose **follow-up**." });
  await user.type(input, "  Keep this  ");
  expect(input).toHaveFocus();
  await user.click(screen.getByRole("button", { name: "Submit answers" }));
  expect(settled()).toEqual([{ method: "POST", path: "/api/questions/request%2F1/answer", body: { answers: { choice: ["B"], followup: ["Keep this"] } } }]);
  await waitFor(() => expect(screen.queryByRole("region")).toBeNull());
});

it("keeps answers for the same pending request, never a replacement reusing the question keys", async () => {
  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
  const user = userEvent.setup();
  const draft = useUi.getState().drafts.t ?? "";
  useUi.getState().setDraft("t", "Unsent chat draft");
  try {
    renderCard();
    const choice = await screen.findByRole("button", { name: /A\s*First/ });
    await user.click(choice);
    await user.type(screen.getByRole("textbox"), "First request only");
    await user.upload(screen.getByLabelText("Attach a file to Choose **follow-up**."), new File(["example"], "first.txt", { type: "text/plain" }));
    expect(await screen.findByText("first.txt")).toBeVisible();
    await act(async () => { await vi.advanceTimersByTimeAsync(1500); });
    expect(screen.getByRole("textbox")).toHaveValue("First request only");
    expect(choice).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByText("first.txt")).toBeVisible();

    mock.questions.reset();
    mock.questions.ask({ ...ask, id: "request/2", questions: [
      ask.questions[0]!, { ...ask.questions[1]!, question: "New follow-up?" },
    ] });
    await act(async () => { await vi.advanceTimersByTimeAsync(1500); });
    expect(await screen.findByRole("textbox", { name: "New follow-up?" })).toHaveValue("");
    expect(screen.getByRole("button", { name: /A\s*First/ })).toHaveAttribute("aria-pressed", "false");
    expect(screen.getByRole("button", { name: "Submit answers" })).toBeDisabled();
    expect(screen.queryByText("first.txt")).toBeNull();
    expect(useUi.getState().drafts.t).toBe("Unsent chat draft");
    expect(settled()).toEqual([]);
  } finally {
    vi.useRealTimers();
    useUi.getState().setDraft("t", draft);
  }
});

it("keeps picks and a custom answer after a failed submission", async () => {
  const user = userEvent.setup();
  renderCard();
  await user.click(await screen.findByRole("button", { name: /A\s*First/ }));
  await user.type(screen.getByRole("textbox"), "Custom");
  refuseAnswer();
  await user.click(screen.getByRole("button", { name: "Submit answers" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Answer every question.");
  expect(screen.getByRole("button", { name: /A\s*First/ })).toHaveAttribute("aria-pressed", "true");
  expect(screen.getByRole("textbox")).toHaveValue("Custom");
  expect(screen.getByRole("button", { name: "Submit answers" })).toBeEnabled();
});

it("links remote question images without creating a media fetch element", async () => {
  ask.questions[0]!.question = "Choose **![Diagram](https://remote.example/diagram.svg)** or ![Other](http://remote.example/a.png).\n\n<svg onload=unsafe()></svg>";
  const { container } = renderCard();
  expect(await screen.findByRole("link", { name: "Diagram" })).toHaveAttribute("href", "https://remote.example/diagram.svg");
  expect(screen.getByRole("link", { name: "Other" })).toHaveAttribute("href", "http://remote.example/a.png");
  expect(container.querySelector("img, video, iframe, svg[onload], script")).toBeNull();
  expect(container).toHaveTextContent("<svg onload=unsafe()></svg>");
});

function atCheckout(cwd: string) {
  window.location.hash = "#/threads/t";
  const thread: Thread = { id: "t", project_id: "p", title: "Question", engine: "codex", model: null,
    cwd, worktree: null, skill_profile: null, scratch: false, active_run: null, last_run_state: null,
    created_at: "", updated_at: "" };
  useWorkspace.setState({ threads: { t: thread } });
}

it.each([
  ["/work/checkout", "docs/shot.png", "docs/shot.png"],
  ["/work/checkout", "docs/my%20shot.png", "docs/my shot.png"],
  ["/work/checkout", "/work/checkout/docs/shot.png", "docs/shot.png"],
  ["C:\\work\\checkout", "C:/work/checkout/docs/my%20shot.png", "docs/my shot.png"],
])("renders a checkout image in a question (%s, %s)", async (cwd, source, path) => {
  atCheckout(cwd);
  ask.questions[0]!.question = `Review **![Checkout diagram](${source})**.`;
  renderCard();
  const image = await screen.findByRole("img", { name: "Checkout diagram" });
  expect(image).toHaveAttribute("src", `/api/threads/t/files/raw?${new URLSearchParams({ path })}`);
  expect(screen.getByRole("button", { name: "Expand Checkout diagram" })).toBeVisible();
});

it("shows an unavailable checkout image without losing the question or answer", async () => {
  const user = userEvent.setup();
  atCheckout("/work/checkout");
  ask.questions[0]!.question = "Review ![Missing](docs/missing.png).";
  renderCard();
  const image = await screen.findByRole("img", { name: "Missing" });
  const option = screen.getByRole("button", { name: /A\s*First/ });
  await user.click(option);
  fireEvent.error(image);
  expect(screen.getByText("Image unavailable · Missing")).toBeVisible();
  expect(screen.queryByRole("img", { name: "Missing" })).toBeNull();
  expect(option).toBeEnabled();
  expect(option).toHaveAttribute("aria-pressed", "true");
  expect(screen.getByRole("button", { name: "Dismiss" })).toBeEnabled();
});

it("leaves outside-root and file URLs inert in question prose", async () => {
  atCheckout("/work/checkout");
  const prose = "![Outside](/other/shot.png) ![Sibling](/work/checkout-other/shot.png) ![File](file:///work/checkout/shot.png)";
  ask.questions[0]!.question = prose;
  const { container } = renderCard();
  await screen.findByRole("region", { name: "Question from the agent" });
  expect(container.querySelector("img, video, iframe")).toBeNull();
  expect(container).toHaveTextContent(prose);
});

it("does not resolve checkout media without a thread route", async () => {
  atCheckout("/work/checkout");
  window.location.hash = "#/";
  ask.questions[0]!.question = "![Checkout](docs/shot.png)";
  const { container } = renderCard();
  await screen.findByRole("region", { name: "Question from the agent" });
  expect(container.querySelector("img")).toBeNull();
  expect(container).toHaveTextContent("![Checkout](docs/shot.png)");
});

it("dismisses without submitting selected or custom answers", async () => {
  const user = userEvent.setup(); renderCard();
  await user.click(await screen.findByRole("button", { name: "Dismiss" }));
  expect(settled()).toEqual([{ method: "POST", path: "/api/questions/request%2F1/dismiss" }]);
});

it("replaces a single choice with custom text and retains that answer after failure", async () => {
  ask.questions[0]!.allow_other = true;
  const user = userEvent.setup();
  renderCard();
  const choice = await screen.findByRole("group", { name: "Choice" });
  const option = within(choice).getByRole("button", { name: /A\s*First/ });
  await user.click(option);
  const custom = within(choice).getByRole("textbox");
  await user.type(custom, "Different approach");
  expect(option).toHaveAttribute("aria-pressed", "false");
  expect(custom).toHaveFocus();
  await user.type(screen.getByRole("textbox", { name: "Choose **follow-up**." }), "Keep this");
  refuseAnswer();
  await user.click(screen.getByRole("button", { name: "Submit answers" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Answer every question.");
  expect(custom).toHaveValue("Different approach");
  expect(option).toHaveAttribute("aria-pressed", "false");
  await user.click(screen.getByRole("button", { name: "Submit answers" }));
  await waitFor(() => expect(settled()).toHaveLength(2));
  expect(settled()[1]).toEqual({ method: "POST", path: "/api/questions/request%2F1/answer", body: {
    answers: { choice: ["Different approach"], followup: ["Keep this"] },
  } });
  expect(mock.questions.all[0]?.state).toBe("answered");
});

it("selecting an offered answer by keyboard clears custom text", async () => {
  ask.questions[0]!.allow_other = true;
  const user = userEvent.setup(); renderCard();
  const choice = await screen.findByRole("group", { name: "Choice" });
  const custom = within(choice).getByRole("textbox");
  await user.type(custom, "Different approach");
  const option = within(choice).getByRole("button", { name: /B\s*Second/ });
  option.focus(); await user.keyboard("{Enter}");
  expect(custom).toHaveValue("");
  expect(option).toHaveAttribute("aria-pressed", "true"); expect(option).toHaveFocus();
  await user.type(custom, "  ");
  expect(option).toHaveAttribute("aria-pressed", "true");
  await user.clear(custom);
  expect(option).toHaveAttribute("aria-pressed", "true");
  await user.type(custom, "Replacement"); await user.clear(custom);
  expect(option).toHaveAttribute("aria-pressed", "false");
  expect(screen.getByRole("button", { name: "Submit answers" })).toBeDisabled();
});

it("keeps multiple offered choices but switches exclusively between them and custom text", async () => {
  ask.questions[0]!.multi_select = true; ask.questions[0]!.allow_other = true;
  const user = userEvent.setup(); renderCard();
  const choice = await screen.findByRole("group", { name: "Choice" });
  const a = within(choice).getByRole("button", { name: /A\s*First/ });
  const b = within(choice).getByRole("button", { name: /B\s*Second/ });
  const custom = within(choice).getByRole("textbox");
  await user.click(a); await user.click(b);
  expect(a).toHaveAttribute("aria-pressed", "true"); expect(b).toHaveAttribute("aria-pressed", "true");
  await user.type(custom, "  ");
  expect(a).toHaveAttribute("aria-pressed", "true"); expect(b).toHaveAttribute("aria-pressed", "true");
  await user.type(custom, "Different approach");
  expect(a).toHaveAttribute("aria-pressed", "false"); expect(b).toHaveAttribute("aria-pressed", "false");
  await user.click(a); expect(custom).toHaveValue(""); await user.click(b);
  await user.type(screen.getByRole("textbox", { name: "Choose **follow-up**." }), "Keep this");
  await user.click(screen.getByRole("button", { name: "Submit answers" }));
  expect(settled()).toEqual([{ method: "POST", path: "/api/questions/request%2F1/answer", body: {
    answers: { choice: ["A", "B"], followup: ["Keep this"] },
  } }]);
});

it("uploads a file for a custom answer and keeps it with that question", async () => {
  const user = userEvent.setup();
  renderCard();
  const choice = await screen.findByRole("group", { name: "Choice" });
  await user.click(within(choice).getByRole("button", { name: /A\s*First/ }));
  const followup = screen.getByRole("group", { name: "Choose **follow-up**." });
  await user.type(within(followup).getByRole("textbox"), "See the trace");
  const file = new File(["trace"], "trace.txt", { type: "text/plain" });
  await user.upload(screen.getByLabelText("Attach a file to Choose **follow-up**."), file);
  expect(await screen.findByText("trace.txt")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Submit answers" }));
  expect(wire().filter((call) => call.path.startsWith("/api/threads/t/attachments"))).toEqual([{ method: "POST", path: "/api/threads/t/attachments?name=trace.txt" }]);
  expect(settled()).toEqual([{ method: "POST", path: "/api/questions/request%2F1/answer", body: {
    answers: { choice: ["A"], followup: ["See the trace"] },
    attachments: { followup: [expect.stringMatching(/^att-/)] },
  } }]);
});

it("exposes Attach a file as a keyboard-focusable button that activates the hidden file input", async () => {
  const user = userEvent.setup();
  renderCard();
  await screen.findByRole("group", { name: "Choose **follow-up**." });
  const attachButton = screen.getByRole("button", { name: "Attach a file" });
  const fileInput = screen.getByLabelText("Attach a file to Choose **follow-up**.") as HTMLInputElement;
  expect(fileInput.type).toBe("file");
  expect(fileInput.hidden).toBe(true);
  const clickSpy = vi.spyOn(fileInput, "click");

  attachButton.focus();
  expect(attachButton).toHaveFocus();
  await user.keyboard("{Enter}");
  expect(clickSpy).toHaveBeenCalledTimes(1);
});

it("keys 1-9 pick an option, and Enter submits only from the panel itself", async () => {
  ask.questions = [{ ...ask.questions[0]!, question: "See [the docs](https://example.com/docs)." }];
  const user = userEvent.setup();
  renderCard();
  const panel = await screen.findByRole("region", { name: "Question from the agent" });
  const first = within(panel).getByRole("button", { name: /A\s*First/ });
  first.focus();
  await user.keyboard("2");
  expect(within(panel).getByRole("button", { name: /B\s*Second/ })).toHaveAttribute("aria-pressed", "true");
  // A link keeps Enter for itself, so nothing is sent.
  within(panel).getByRole("link", { name: "the docs" }).focus();
  await user.keyboard("{Enter}");
  expect(settled()).toEqual([]);
  panel.focus();
  await user.keyboard("{Enter}");
  expect(settled()).toEqual([{ method: "POST", path: "/api/questions/request%2F1/answer", body: { answers: { choice: ["B"] } } }]);
});

const choiceQuestion = (id: string, header: string, labels: string[], allowOther = true) => ({
  id,
  header,
  question: `Choose a ${header.toLowerCase()}.`,
  options: labels.map((label) => ({ label, description: "" })),
  multi_select: false,
  allow_other: allowOther,
  secret: false,
});

const freeTextQuestion = (id: string, header: string, question = "Type your own answer", secret = false) => ({
  id,
  header,
  question,
  options: [],
  multi_select: false,
  allow_other: true,
  secret,
});

it("collapses a live '(other)' companion into its preceding choice question and settles with both keys", async () => {
  ask.questions = [
    choiceQuestion("work_mode", "Work mode", ["isolated", "simple", "parallel"], true),
    freeTextQuestion("work_mode_other", "Work mode (other)"),
  ];
  const user = userEvent.setup();
  const { container } = renderCard();

  const legend = await screen.findByText("Work mode");
  expect(legend.tagName).toBe("LEGEND");
  expect([...container.querySelectorAll("fieldset")].map((el) => el.querySelector("legend")?.textContent)).toEqual([
    "Work mode",
  ]);
  expect(screen.getAllByPlaceholderText("Other answer")).toHaveLength(1);
  expect(screen.getAllByLabelText(/Attach a file to /)).toHaveLength(1);
  expect(screen.queryByText("Work mode (other)")).toBeNull();
  expect(screen.queryByText("Type your own answer")).toBeNull();

  const submit = screen.getByRole("button", { name: "Submit answers" });
  expect(submit).toBeDisabled();
  await user.click(screen.getByRole("button", { name: /parallel/ }));
  expect(submit).toBeEnabled();

  await user.click(submit);
  await waitFor(() => expect(settled()).toHaveLength(1));
  expect(settled()).toEqual([
    {
      method: "POST",
      path: "/api/questions/request%2F1/answer",
      body: { answers: { work_mode: ["parallel"], work_mode_other: [] } },
    },
  ]);
  expect(mock.questions.all[0]?.state).toBe("answered");
});

it("sends custom text and attachment for a collapsed companion when allow_other is true", async () => {
  ask.questions = [
    choiceQuestion("work_mode", "Work mode", ["isolated", "simple", "parallel"], true),
    freeTextQuestion("work_mode_other", "Work mode (other)"),
  ];
  const user = userEvent.setup();
  renderCard();

  const textbox = await screen.findByPlaceholderText("Other answer");
  const submit = screen.getByRole("button", { name: "Submit answers" });
  expect(submit).toBeDisabled();

  await user.type(textbox, "custom hybrid");
  expect(submit).toBeEnabled();

  const file = new File(["notes"], "notes.txt", { type: "text/plain" });
  await user.upload(screen.getByLabelText("Attach a file to Choose a work mode."), file);
  expect(await screen.findByText("notes.txt")).toBeVisible();

  await user.click(submit);
  await waitFor(() => expect(settled()).toHaveLength(1));
  expect(settled()).toEqual([
    {
      method: "POST",
      path: "/api/questions/request%2F1/answer",
      body: {
        answers: { work_mode: ["custom hybrid"], work_mode_other: ["custom hybrid"] },
        attachments: { work_mode: [expect.stringMatching(/^att-/)] },
      },
    },
  ]);
  expect(mock.questions.all[0]?.state).toBe("answered");
});

it("keeps one Other answer box when primary allow_other is false and routes picked vs typed answers", async () => {
  ask.questions = [
    choiceQuestion("work_mode", "Work mode", ["isolated", "simple", "parallel"], false),
    freeTextQuestion("work_mode_other", "Work mode (other)"),
  ];
  const user = userEvent.setup();
  const firstRender = renderCard();

  await screen.findByText("Work mode");
  expect(screen.getAllByPlaceholderText("Other answer")).toHaveLength(1);
  await user.click(screen.getByRole("button", { name: /parallel/ }));
  await user.click(screen.getByRole("button", { name: "Submit answers" }));
  await waitFor(() => expect(settled()).toHaveLength(1));
  expect(settled()[0]).toEqual({
    method: "POST",
    path: "/api/questions/request%2F1/answer",
    body: { answers: { work_mode: ["parallel"], work_mode_other: [] } },
  });
  firstRender.unmount();

  ask = structuredClone(baseAsk);
  ask.id = "request/2";
  ask.questions = [
    choiceQuestion("work_mode", "Work mode", ["isolated", "simple", "parallel"], false),
    freeTextQuestion("work_mode_other", "Work mode (other)"),
  ];
  mock = installMockFetch();
  renderCard();

  await user.type(await screen.findByPlaceholderText("Other answer"), "custom hybrid");
  await user.click(screen.getByRole("button", { name: "Submit answers" }));
  await waitFor(() => expect(settled()).toHaveLength(1));
  expect(settled()[0]).toEqual({
    method: "POST",
    path: "/api/questions/request%2F2/answer",
    body: { answers: { work_mode: [], work_mode_other: ["custom hybrid"] } },
  });
});

it("collapses multiple companions independently into their respective preceding choice questions", async () => {
  ask.questions = [
    choiceQuestion("work_mode", "Work mode", ["isolated", "parallel"], true),
    freeTextQuestion("work_mode_other", "Work mode (other)"),
    choiceQuestion("scope", "Scope", ["full", "minimal"], true),
    freeTextQuestion("scope_other", "Scope (other)"),
  ];
  const user = userEvent.setup();
  const { container } = renderCard();

  await screen.findByText("Work mode");
  expect([...container.querySelectorAll("fieldset")].map((el) => el.querySelector("legend")?.textContent)).toEqual([
    "Work mode",
    "Scope",
  ]);
  const submit = screen.getByRole("button", { name: "Submit answers" });
  expect(submit).toBeDisabled();

  await user.click(screen.getByRole("button", { name: /parallel/ }));
  expect(submit).toBeDisabled();

  await user.click(screen.getByRole("button", { name: /minimal/ }));
  expect(submit).toBeEnabled();

  await user.click(submit);
  await waitFor(() => expect(settled()).toHaveLength(1));
  expect(settled()[0]).toEqual({
    method: "POST",
    path: "/api/questions/request%2F1/answer",
    body: {
      answers: {
        work_mode: ["parallel"],
        work_mode_other: [],
        scope: ["minimal"],
        scope_other: [],
      },
    },
  });
});

it("collapses id-paired 'Other' and headerless prompt-only companions", async () => {
  ask.questions = [
    choiceQuestion("q1", "Mode", ["fast", "safe"], true),
    freeTextQuestion("q1_other", "Other", "Anything else?"),
  ];
  const user = userEvent.setup();
  const firstRender = renderCard();
  await screen.findByText("Mode");
  expect(firstRender.container.querySelectorAll("fieldset")).toHaveLength(1);
  await user.click(screen.getByRole("button", { name: /fast/ }));
  await user.click(screen.getByRole("button", { name: "Submit answers" }));
  await waitFor(() => expect(settled()).toHaveLength(1));
  expect(settled()[0]).toEqual({
    method: "POST",
    path: "/api/questions/request%2F1/answer",
    body: { answers: { q1: ["fast"], q1_other: [] } },
  });
  firstRender.unmount();

  ask = structuredClone(baseAsk);
  ask.id = "request/2";
  ask.questions = [
    choiceQuestion("mode", "Mode", ["fast", "safe"], true),
    freeTextQuestion("custom_note", "", "Type your own answer"),
  ];
  mock = installMockFetch();
  const secondRender = renderCard();
  await screen.findByText("Mode");
  expect(secondRender.container.querySelectorAll("fieldset")).toHaveLength(1);
  await user.click(screen.getByRole("button", { name: /safe/ }));
  await user.click(screen.getByRole("button", { name: "Submit answers" }));
  await waitFor(() => expect(settled()).toHaveLength(1));
  expect(settled()[0]).toEqual({
    method: "POST",
    path: "/api/questions/request%2F2/answer",
    body: { answers: { mode: ["safe"], custom_note: [] } },
  });
});

it("does not collapse prefix traps, genuine follow-ups, extra free-text after a pair, secret inputs, or standalone free-text", async () => {
  const user = userEvent.setup();

  // 1. Prefix trap ("Work" + "Workspace (other)")
  ask.questions = [
    choiceQuestion("work", "Work", ["a", "b"], true),
    freeTextQuestion("workspace_other", "Workspace (other)"),
  ];
  const r1 = renderCard();
  await screen.findByText("Work");
  expect([...r1.container.querySelectorAll("fieldset")].map((el) => el.querySelector("legend")?.textContent)).toEqual([
    "Work",
    "Workspace (other)",
  ]);
  await user.click(within(screen.getByRole("group", { name: "Work" })).getByRole("button", { name: /a/ }));
  expect(screen.getByRole("button", { name: "Submit answers" })).toBeDisabled();
  r1.unmount();

  // 2. Genuine follow-up ("Choice" + "Choose **follow-up**.")
  ask = structuredClone(baseAsk);
  mock = installMockFetch();
  const r2 = renderCard();
  await screen.findByText("Choice");
  expect([...r2.container.querySelectorAll("fieldset")].map((el) => el.querySelector("legend")?.textContent)).toEqual([
    "Choice",
    "Choose **follow-up**.",
  ]);
  await user.click(screen.getByRole("button", { name: /A\s*First/ }));
  expect(screen.getByRole("button", { name: "Submit answers" })).toBeDisabled();
  r2.unmount();

  // 3. 3rd free-text question after an already-paired (other)
  ask = structuredClone(baseAsk);
  ask.questions = [
    choiceQuestion("work_mode", "Work mode", ["isolated", "parallel"], true),
    freeTextQuestion("work_mode_other", "Work mode (other)"),
    freeTextQuestion("extra", "Other", "Type your own answer"),
  ];
  mock = installMockFetch();
  const r3 = renderCard();
  await screen.findByText("Work mode");
  expect([...r3.container.querySelectorAll("fieldset")].map((el) => el.querySelector("legend")?.textContent)).toEqual([
    "Work mode",
    "Other",
  ]);
  await user.click(screen.getByRole("button", { name: /isolated/ }));
  expect(screen.getByRole("button", { name: "Submit answers" })).toBeDisabled();
  r3.unmount();

  // 4. Secret follow-up (secret: true)
  ask = structuredClone(baseAsk);
  ask.questions = [
    choiceQuestion("work_mode", "Work mode", ["isolated", "parallel"], true),
    freeTextQuestion("work_mode_other", "Work mode (other)", "Type your own answer", true),
  ];
  mock = installMockFetch();
  const r4 = renderCard();
  await screen.findByText("Work mode");
  expect([...r4.container.querySelectorAll("fieldset")].map((el) => el.querySelector("legend")?.textContent)).toEqual([
    "Work mode",
    "Work mode (other)",
  ]);
  await user.click(screen.getByRole("button", { name: /isolated/ }));
  expect(screen.getByRole("button", { name: "Submit answers" })).toBeDisabled();
  r4.unmount();

  // 5. Standalone free-text "Type your own answer" (no preceding choice question)
  ask = structuredClone(baseAsk);
  ask.questions = [freeTextQuestion("solo", "", "Type your own answer")];
  mock = installMockFetch();
  const r5 = renderCard();
  await screen.findByRole("group", { name: "Type your own answer" });
  expect(r5.container.querySelectorAll("fieldset")).toHaveLength(1);
  expect(screen.getByRole("button", { name: "Submit answers" })).toBeDisabled();
});

it("resets the question file input after an upload refusal so the same file can be retried while preserving typed answers", async () => {
  const user = userEvent.setup();
  renderCard();
  const followup = await screen.findByRole("group", { name: "Choose **follow-up**." });
  const text = within(followup).getByRole("textbox");
  await user.type(text, "Keep answer");
  const picker = screen.getByLabelText("Attach a file to Choose **follow-up**.") as HTMLInputElement;
  const file = new File(["trace"], "retry.txt", { type: "text/plain" });
  mock.fail("/api/threads/t/attachments", 1, 413, "file_too_large", "File is too large.");
  await user.upload(picker, file);
  expect(await screen.findByText(/Couldn't attach that file/)).toBeVisible();
  expect(picker.value).toBe("");
  expect(text).toHaveValue("Keep answer");

  await user.upload(picker, file);
  expect(await screen.findByText("retry.txt")).toBeVisible();
  expect(wire().filter((call) => call.path.startsWith("/api/threads/t/attachments"))).toHaveLength(2);
  expect(picker.value).toBe("");
  expect(text).toHaveValue("Keep answer");
});
