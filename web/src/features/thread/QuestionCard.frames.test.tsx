import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../mock/api";
import type { Question, QuestionRequest, Thread } from "../../api/types";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { installMockFetch, setViewportWidth } from "../../test-support";
import { QuestionCard } from "./QuestionCard";

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
});
afterEach(() => vi.unstubAllGlobals());

const threadId = "frame-question-thread";

const makeAsk = (questions: Question[], id = "frame-question-1"): QuestionRequest => ({
  id,
  thread_id: threadId,
  run_id: "r",
  state: "pending",
  answers: null,
  attachments: null,
  decided_by: null,
  decided_at: null,
  created_at: "",
  questions,
});

const ask: QuestionRequest = makeAsk([
  {
    id: "landing",
    header: "Landing page",
    question: "Where should people land when next points outside the app?",
    options: [{ label: "The home page, /", description: "" }, { label: "The page they were on before signing in", description: "" }],
    multi_select: false,
    allow_other: true,
    secret: false,
  },
]);

function atThread(cwd = "/work/checkout") {
  window.location.hash = `#/threads/${threadId}`;
  const thread: Thread = {
    id: threadId,
    project_id: "p",
    title: "Fix login redirect",
    engine: "codex",
    model: null,
    cwd,
    worktree: null,
    skill_profile: null,
    scratch: false,
    active_run: null,
    last_run_state: null,
    created_at: "",
    updated_at: "",
  };
  useWorkspace.setState({ threads: { [threadId]: thread } });
}

function clickLink(element: Element) {
  let intercepted = false;
  const watch = (event: Event) => {
    intercepted = event.defaultPrevented;
    event.preventDefault();
  };
  document.addEventListener("click", watch);
  try {
    fireEvent.click(element);
  } finally {
    document.removeEventListener("click", watch);
  }
  return intercepted;
}

function withSvgGeometry() {
  const proto = SVGElement.prototype as unknown as Record<string, unknown>;
  const prevBBox = Object.getOwnPropertyDescriptor(proto, "getBBox");
  const prevTextLen = Object.getOwnPropertyDescriptor(proto, "getComputedTextLength");
  proto.getBBox = () => ({ x: 0, y: 0, width: 20, height: 10 });
  proto.getComputedTextLength = () => 20;
  return () => {
    if (prevBBox) Object.defineProperty(proto, "getBBox", prevBBox);
    else Reflect.deleteProperty(proto, "getBBox");
    if (prevTextLen) Object.defineProperty(proto, "getComputedTextLength", prevTextLen);
    else Reflect.deleteProperty(proto, "getComputedTextLength");
  };
}

function expectChoice(card: HTMLElement, key: string, label: string) {
  const button = within(card).getByRole("button", { name: label });
  expect(button).toBeEnabled();
  expect(button).toHaveAttribute("data-option", key);
}

it("question: draws The agent asks, numbered choices, Other answer, Attach a file, Dismiss and a Submit answers that waits for an answer", async () => {
  const user = userEvent.setup();
  mock.questions.ask(ask);
  render(<QuestionCard threadId={threadId} waiting />);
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

it("question-rich-markdown: renders headings, emphasis, lists, quotes, tables, code, a strict inline Mermaid diagram, and code fallback for invalid Mermaid above the choices", { timeout: 15_000 }, async () => {
  const restoreSvg = withSvgGeometry();
  try {
    const prose = [
      "### Redirect rules",
      "",
      "The handler ignores `next`. Two ways to fix it:",
      "",
      "- **Use `next`** when it points inside the app.",
      "- Go to `/home` every time.",
      "",
      "> Keep the redirect inside the origin.",
      "",
      "| Target | Result |",
      "| --- | --- |",
      "| `/billing` | Allowed |",
      "",
      "```ts",
      "const next = safePath(query.next);",
      "```",
      "",
      "```mermaid",
      'flowchart LR\n  A["/login?next=/billing"]-->B["check"]\n  B-->C["/billing"]',
      "```",
    ].join("\n");
    mock.questions.ask(
      makeAsk(
        [
          {
            id: "target",
            header: "Which target should the redirect use?",
            question: prose,
            options: [{ label: "Use next", description: "" }, { label: "Go to /home", description: "" }],
            multi_select: false,
            allow_other: true,
            secret: false,
          },
          {
            id: "broken",
            header: "Incomplete diagram",
            question: "```mermaid\nflowchart LR\n  A-->",
            options: [],
            multi_select: false,
            allow_other: true,
            secret: false,
          },
        ],
        "frame-question-rich-markdown",
      ),
    );
    render(<QuestionCard threadId={threadId} waiting />);
    const card = await screen.findByRole("region", { name: "Question from the agent" });
    expect(within(card).getByText("The agent asks")).toBeInTheDocument();
    const target = within(card).getByRole("group", { name: "Which target should the redirect use?" });
    expect(within(target).getByRole("heading", { name: "Redirect rules" })).toBeVisible();
    expect(within(target).getByText(/Two ways to fix it:/)).toBeVisible();
    const markdown = target.querySelector<HTMLElement>(".md");
    expect(markdown).not.toBeNull();
    expect(within(markdown!).getByText((_, node) => node?.tagName === "STRONG" && node.textContent === "Use next")).toBeVisible();
    expect(within(target).getByRole("list").children).toHaveLength(2);
    expect(target.querySelector("blockquote")).toHaveTextContent("Keep the redirect inside the origin.");
    expect(within(target).getByRole("table")).toHaveTextContent("Target");
    expect(target.querySelector('pre[data-lang="ts"] code')).toHaveTextContent("const next = safePath(query.next);");

    const diagram = await within(target).findByRole("img", { name: "Diagram" }, { timeout: 10_000 });
    expect(diagram.querySelector("svg")).not.toBeNull();
    expect(card.querySelector("iframe")).toBeNull();

    const choices = [...target.querySelectorAll<HTMLButtonElement>("button[data-option]")];
    expect(choices.map((choice) => choice.textContent)).toEqual(["1Use next", "2Go to /home"]);
    expect(diagram.compareDocumentPosition(choices[0]!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();

    const broken = within(card).getByRole("group", { name: "Incomplete diagram" });
    expect(broken.querySelector(".md-diagram")).toBeNull();
    expect(broken.querySelector('pre[data-lang="mermaid"] code')).toHaveTextContent("A-->");

    expect(within(target).getByRole("textbox")).toHaveAttribute("placeholder", "Other answer");
    expect(within(card).getAllByText("Attach a file")).toHaveLength(2);
    expect(within(card).getByRole("button", { name: "Dismiss" })).toBeEnabled();
    expect(within(card).getByRole("button", { name: "Submit answers" })).toBeDisabled();
  } finally {
    restoreSvg();
  }
});

it("question-rich-image: resolves checkout images, opens the lightbox with zoom, Copy path, Copy image and Save, and shows Image unavailable on load error", async () => {
  const user = userEvent.setup();
  atThread("/work/checkout");
  const questionText = [
    "Is this the screen you mean?",
    "",
    "![Login redirect](docs/login-redirect.png)",
    "![Encoded](docs/my%20shot.png)",
    "![Absolute](/work/checkout/docs/abs.png)",
    "![Broken](docs/broken.png)",
  ].join("\n");
  mock.questions.ask(
    makeAsk(
      [
        {
          id: "image",
          header: "Which target should the redirect use?",
          question: questionText,
          options: [{ label: "Use next", description: "" }],
          multi_select: false,
          allow_other: true,
          secret: false,
        },
      ],
      "frame-question-rich-image",
    ),
  );
  render(<QuestionCard threadId={threadId} waiting />);
  const card = await screen.findByRole("region", { name: "Question from the agent" });
  expect(within(card).getByText("The agent asks")).toBeInTheDocument();
  expect(within(card).getByText("Which target should the redirect use?")).toBeInTheDocument();
  expect(within(card).getByText("Is this the screen you mean?")).toBeInTheDocument();

  const rel = await within(card).findByRole("img", { name: "Login redirect" });
  expect(rel).toHaveAttribute("src", `/api/threads/${threadId}/files/raw?${new URLSearchParams({ path: "docs/login-redirect.png" })}`);
  expect(within(card).getByRole("img", { name: "Encoded" })).toHaveAttribute(
    "src",
    `/api/threads/${threadId}/files/raw?${new URLSearchParams({ path: "docs/my shot.png" })}`,
  );
  expect(within(card).getByRole("img", { name: "Absolute" })).toHaveAttribute(
    "src",
    `/api/threads/${threadId}/files/raw?${new URLSearchParams({ path: "docs/abs.png" })}`,
  );

  const expand = within(card).getByRole("button", { name: "Expand Login redirect" });
  await user.click(expand);
  const dialog = await screen.findByRole("dialog", { name: "Login redirect" });
  expect(within(dialog).getByText("100%")).toBeVisible();
  await user.click(within(dialog).getByRole("button", { name: "Zoom in" }));
  expect(within(dialog).getByText("125%")).toBeVisible();
  expect(within(dialog).getByRole("img", { name: "Login redirect" })).toHaveStyle({ transform: "scale(1.25)" });
  expect(within(dialog).getByRole("button", { name: "Zoom out" })).toBeInTheDocument();
  expect(within(dialog).getByRole("button", { name: "Copy path" })).toBeInTheDocument();
  expect(within(dialog).getByRole("button", { name: "Copy image" })).toBeInTheDocument();
  const save = within(dialog).getByRole("link", { name: "Save" });
  expect(save).toHaveAttribute(
    "href",
    `/api/threads/${threadId}/files/raw?${new URLSearchParams({ path: "docs/login-redirect.png" })}&download=true`,
  );
  expect(save).toHaveAttribute("download", "login-redirect.png");
  await user.click(within(dialog).getByRole("button", { name: "Close" }));
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(expand).toHaveFocus();

  fireEvent.error(within(card).getByRole("img", { name: "Broken" }));
  expect(within(card).getByText("Image unavailable · Broken")).toBeVisible();
  expect(within(card).queryByRole("img", { name: "Broken" })).toBeNull();

  expectChoice(card, "1", "Use next");
  expect(within(card).getByRole("textbox")).toHaveAttribute("placeholder", "Other answer");
  expect(within(card).getByText("Attach a file")).toBeInTheDocument();
  expect(within(card).getByRole("button", { name: "Dismiss" })).toBeEnabled();
  expect(within(card).getByRole("button", { name: "Submit answers" })).toBeDisabled();
});

it("question-rich-remote: renders remote images as links (falling back to Image) and honours the linkTarget setting without loading media", async () => {
  atThread("/work/checkout");
  const questionText = "See the mock-up:\n\n![Login redirect mock-up](https://remote.example/login-redirect.png)\n\n![](http://remote.example/plain.png)";
  mock.questions.ask(
    makeAsk(
      [
        {
          id: "remote",
          header: "Which target should the redirect use?",
          question: questionText,
          options: [{ label: "Use next", description: "" }],
          multi_select: false,
          allow_other: true,
          secret: false,
        },
      ],
      "frame-question-rich-remote",
    ),
  );
  render(<QuestionCard threadId={threadId} waiting />);
  const card = await screen.findByRole("region", { name: "Question from the agent" });
  expect(within(card).getByText("The agent asks")).toBeInTheDocument();
  expect(within(card).getByText("Which target should the redirect use?")).toBeInTheDocument();
  expect(within(card).getByText("See the mock-up:")).toBeInTheDocument();
  expect(card.querySelector("img, video, iframe")).toBeNull();

  const named = within(card).getByRole("link", { name: "Login redirect mock-up" });
  expect(named).toHaveAttribute("href", "https://remote.example/login-redirect.png");
  expect(named).toHaveAttribute("target", "_blank");
  expect(named).toHaveAttribute("rel", "noreferrer noopener");

  const unnamed = within(card).getByRole("link", { name: "Image" });
  expect(unnamed).toHaveAttribute("href", "http://remote.example/plain.png");

  // With linkTarget set to system (default), clicking leaves navigation to the browser rather than the panel.
  expect(clickLink(unnamed)).toBe(false);
  expect(useUi.getState().previewRequest).toBeNull();

  // With linkTarget set to in-app on a thread route, clicking intercepts navigation and opens the browser panel.
  useUi.setState({ linkTarget: "in-app" });
  expect(clickLink(named)).toBe(true);
  expect(useUi.getState().previewRequest).toBe("https://remote.example/login-redirect.png");
  expect(useUi.getState().panelOpen).toBe(true);
  expect(useUi.getState().panelTab).toBe("browser");

  expectChoice(card, "1", "Use next");
  expect(within(card).getByRole("textbox")).toHaveAttribute("placeholder", "Other answer");
  expect(within(card).getByText("Attach a file")).toBeInTheDocument();
  expect(within(card).getByRole("button", { name: "Dismiss" })).toBeEnabled();
  expect(within(card).getByRole("button", { name: "Submit answers" })).toBeDisabled();
});

it("question-rich-inert: keeps raw HTML/SVG, outside/file paths, and no-thread paths as literal text and marks failed local loads unavailable", async () => {
  atThread("/work/checkout");
  const questionText = [
    "Raw tags stay as text:",
    "",
    "<script>unsafe()</script>",
    "",
    "<svg onload=unsafe()></svg>",
    "",
    "![Outside](/tmp/outside.png)",
    "",
    "![File](file:///work/checkout/shot.png)",
    "",
    "![Missing screen](docs/missing.png)",
    "",
    "![Traversal](..%2F..%2Foutside.png)",
  ].join("\n");
  mock.questions.ask(
    makeAsk(
      [
        {
          id: "inert",
          header: "Which target should the redirect use?",
          question: questionText,
          options: [{ label: "Use next", description: "" }],
          multi_select: false,
          allow_other: true,
          secret: false,
        },
      ],
      "frame-question-rich-inert",
    ),
  );
  const first = render(<QuestionCard threadId={threadId} waiting />);
  const card = await screen.findByRole("region", { name: "Question from the agent" });
  expect(within(card).getByText("The agent asks")).toBeInTheDocument();
  expect(within(card).getByText("Which target should the redirect use?")).toBeInTheDocument();
  expect(within(card).getByText("Raw tags stay as text:")).toBeInTheDocument();
  expect(within(card).getByText("<script>unsafe()</script>")).toBeVisible();
  expect(within(card).getByText("<svg onload=unsafe()></svg>")).toBeVisible();
  expect(within(card).getByText("![Outside](/tmp/outside.png)")).toBeVisible();
  expect(within(card).getByText("![File](file:///work/checkout/shot.png)")).toBeVisible();
  expect(card.querySelector("script, svg[onload], iframe, video")).toBeNull();

  fireEvent.error(within(card).getByRole("img", { name: "Missing screen" }));
  fireEvent.error(within(card).getByRole("img", { name: "Traversal" }));
  expect(within(card).getByText("Image unavailable · Missing screen")).toBeVisible();
  expect(within(card).getByText("Image unavailable · Traversal")).toBeVisible();
  expect(card.querySelector("img")).toBeNull();

  expectChoice(card, "1", "Use next");
  expect(within(card).getByRole("textbox")).toHaveAttribute("placeholder", "Other answer");
  expect(within(card).getByText("Attach a file")).toBeInTheDocument();
  expect(within(card).getByRole("button", { name: "Dismiss" })).toBeEnabled();
  expect(within(card).getByRole("button", { name: "Submit answers" })).toBeDisabled();
  first.unmount();

  // Without a thread route, a relative checkout image also stays literal Markdown text.
  const noRouteThread = `${threadId}-no-route`;
  window.location.hash = "#/";
  mock.questions.reset();
  mock.questions.ask({
    ...makeAsk(
      [
        {
          id: "no-thread",
          header: "Which target should the redirect use?",
          question: "![Checkout](docs/login-redirect.png)",
          options: [{ label: "Use next", description: "" }],
          multi_select: false,
          allow_other: true,
          secret: false,
        },
      ],
      "frame-question-rich-inert-nothread",
    ),
    thread_id: noRouteThread,
  });
  render(<QuestionCard threadId={noRouteThread} waiting />);
  const second = await screen.findByRole("region", { name: "Question from the agent" });
  expect(second.querySelector("img")).toBeNull();
  expect(within(second).getByText("![Checkout](docs/login-redirect.png)")).toBeVisible();
});

it("question-rich-narrow: keeps the same rich card content at 640 px and pairs it with wrapping and diagram-scroll CSS rules (real 640 px layout needs a browser spec)", async () => {
  setViewportWidth(640);
  atThread("/work/checkout");
  const questionText = "The handler ignores `next`.\n\n![Login redirect](docs/login-redirect.png)";
  mock.questions.ask(
    makeAsk(
      [
        {
          id: "narrow",
          header: "Which target should the redirect use?",
          question: questionText,
          options: [{ label: "Use next", description: "" }],
          multi_select: false,
          allow_other: true,
          secret: false,
        },
      ],
      "frame-question-rich-narrow",
    ),
  );
  render(<QuestionCard threadId={threadId} waiting />);
  const card = await screen.findByRole("region", { name: "Question from the agent" });
  expect(within(card).getByText("The agent asks")).toBeInTheDocument();
  expect(within(card).getByText("Which target should the redirect use?")).toBeInTheDocument();
  expect(within(card).getByText(/The handler ignores/)).toBeInTheDocument();
  expect(within(card).getByRole("img", { name: "Login redirect" })).toHaveAttribute(
    "src",
    `/api/threads/${threadId}/files/raw?${new URLSearchParams({ path: "docs/login-redirect.png" })}`,
  );
  expectChoice(card, "1", "Use next");
  expect(within(card).getByRole("textbox")).toHaveAttribute("placeholder", "Other answer");
  expect(within(card).getByText("Attach a file")).toBeInTheDocument();
  expect(within(card).getByRole("button", { name: "Dismiss" })).toBeEnabled();
  expect(within(card).getByRole("button", { name: "Submit answers" })).toBeDisabled();

  // jsdom computes no box layout; verify the wrapping and diagram scroll rules exist in the stylesheets.
  const threadCss = readFileSync(join(process.cwd(), "src/styles/thread.css"), "utf8");
  const richCss = readFileSync(join(process.cwd(), "src/styles/rich-content.css"), "utf8");
  expect(threadCss).toMatch(/\.md\s*\{[^}]*overflow-wrap:\s*anywhere;/);
  expect(richCss).toMatch(/\.md-diagram\s*\{[^}]*overflow-x:\s*auto;/);
});
