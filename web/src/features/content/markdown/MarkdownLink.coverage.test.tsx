import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { threads } from "../../../../mock/fixtures";
import { parseRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Markdown } from "./Markdown";
import { commitShaOf } from "./MarkdownLink";

const pullHref = "https://github.com/acme/orbyn/pull/42";
const thread = () => threads().find((one) => one.id === "t-approval")!;

/** Clicks and reports whether the app took the click over from the browser. */
const click = (element: Element) => {
  let handled = false;
  const watch = (event: Event) => {
    handled = event.defaultPrevented;
    event.preventDefault();
  };
  document.addEventListener("click", watch);
  try {
    fireEvent.click(element);
  } finally {
    document.removeEventListener("click", watch);
  }
  return handled;
};

const answerCommits = (commits: { sha: string }[] | "fail") => {
  const body = commits === "fail" ? "" : JSON.stringify(commits);
  const fetchMock = vi.fn(async () => ({ ok: commits !== "fail", status: commits === "fail" ? 500 : 200, text: async (): Promise<string> => body, json: async () => ({}) }));
  vi.stubGlobal("fetch", fetchMock);
  return fetchMock;
};

let open: ReturnType<typeof vi.spyOn>;

beforeEach(() => {
  useWorkspace.setState({ threads: Object.fromEntries(threads().map((one) => [one.id, one])) });
  useUi.setState({ pullLinksInApp: true, linkTarget: "system", fileReveal: null, commitReveal: null, previewRequest: null });
  window.location.hash = "#/threads/t-approval";
  open = vi.spyOn(window, "open").mockImplementation(() => null);
});

afterEach(() => {
  open.mockRestore();
  vi.unstubAllGlobals();
  Reflect.deleteProperty(navigator, "clipboard");
});

describe("thread links", () => {
  it("opens the thread it names without leaving a page load behind", () => {
    render(<Markdown text="See [that thread](orbyn://thread/t-other)." />);
    const link = screen.getByRole("link", { name: "that thread" });
    expect(link).toHaveAttribute("href", "#/threads/t-other");
    expect(click(link)).toBe(true);
    expect(parseRoute(window.location.hash)).toMatchObject({ name: "thread", id: "t-other" });
  });
});

describe("file links", () => {
  it("opens the file at its line in the current thread", () => {
    render(<Markdown text="Look at [the module](src/app.ts:12)." />);
    const button = screen.getByRole("button", { name: "the module" });
    expect(button).toHaveAttribute("title", "src/app.ts:12");
    fireEvent.click(button);
    expect(useUi.getState().fileReveal).toMatchObject({ path: "src/app.ts", line: 12, threadId: "t-approval", cwd: thread().cwd });
    expect(useUi.getState().fileReveal).not.toHaveProperty("repoId");
  });

  it("titles a link without a line by its path", () => {
    render(<Markdown text="Look at [the readme](docs/README.md)." />);
    expect(screen.getByRole("button", { name: "the readme" })).toHaveAttribute("title", "docs/README.md");
  });

  it("opens nothing away from a thread", () => {
    window.location.hash = "#/pulls";
    render(<Markdown text="Look at [the module](src/app.ts:12)." />);
    fireEvent.click(screen.getByRole("button", { name: "the module" }));
    expect(useUi.getState().fileReveal).toBeNull();
  });

  it("opens a relative path in the repository the message was drawn in, and an absolute path in none", () => {
    render(<Markdown repoId="planner" text="[rel](src/a.ts) and [abs](/etc/b.ts)" />);
    fireEvent.click(screen.getByRole("button", { name: "rel" }));
    expect(useUi.getState().fileReveal).toMatchObject({ path: "src/a.ts", repoId: "planner" });
    fireEvent.click(screen.getByRole("button", { name: "abs" }));
    expect(useUi.getState().fileReveal).toMatchObject({ path: "/etc/b.ts" });
    expect(useUi.getState().fileReveal).not.toHaveProperty("repoId");
  });

  it("opens in-workspace file:// links and rejects outside file:// and traversal links", () => {
    const cwd = thread().cwd;
    render(
      <Markdown
        text={[
          `[in](file://${cwd}/src/in.ts#L7)`,
          "[outside](file:///etc/passwd)",
          "[traverse](../etc/passwd)",
        ].join(" ")}
      />,
    );
    const inBtn = screen.getByRole("button", { name: "in" });
    expect(inBtn).toHaveAttribute("title", "src/in.ts:7");
    fireEvent.click(inBtn);
    expect(useUi.getState().fileReveal).toMatchObject({ path: "src/in.ts", line: 7, threadId: "t-approval", cwd });
    expect(screen.queryByRole("button", { name: "outside" })).toBeNull();
    expect(screen.queryByRole("button", { name: "traverse" })).toBeNull();
  });

  it("renders inline code file mentions as clickable file links with icons without nesting buttons inside links", () => {
    const { container } = render(
      <Markdown
        text={[
          "Check `lib/markdown.ts`, `crates/orbyn-core/src/agents/usage.rs:42`, and `crew-ui-session-plan-and-docs-plan.md`.",
          "Keep `cancelled` and `v1.2.3` and `/etc/passwd` plain.",
          "Inside link: [`lib/markdown.ts`](https://example.com/docs).",
        ].join(" ")}
      />,
    );

    const mdBtn = screen.getByRole("button", { name: "lib/markdown.ts" });
    expect(mdBtn).toHaveClass("md-file-link", "md-file-link-code");
    expect(mdBtn.querySelector("svg[data-file-kind='script']")).not.toBeNull();
    fireEvent.click(mdBtn);
    expect(useUi.getState().fileReveal).toMatchObject({ path: "lib/markdown.ts", line: null, threadId: "t-approval" });

    const rsBtn = screen.getByRole("button", { name: "crates/orbyn-core/src/agents/usage.rs:42" });
    expect(rsBtn).toHaveAttribute("title", "crates/orbyn-core/src/agents/usage.rs:42");
    expect(rsBtn.querySelector("svg[data-file-kind='rust']")).not.toBeNull();
    fireEvent.click(rsBtn);
    expect(useUi.getState().fileReveal).toMatchObject({ path: "crates/orbyn-core/src/agents/usage.rs", line: 42 });

    const planBtn = screen.getByRole("button", { name: "crew-ui-session-plan-and-docs-plan.md" });
    expect(planBtn.querySelector("svg[data-file-kind='markdown']")).not.toBeNull();

    expect(screen.queryByRole("button", { name: "cancelled" })).toBeNull();
    expect(screen.queryByRole("button", { name: "v1.2.3" })).toBeNull();
    expect(screen.queryByRole("button", { name: "/etc/passwd" })).toBeNull();
    expect(container.querySelector("a button")).toBeNull();
  });

  it("never nests buttons inside <details><summary> for inline code or file links", () => {
    render(
      <Markdown text="<details><summary>Inspect `lib/markdown.ts` and [plan](docs/plan.md)</summary>Body</details>" />,
    );
    const summaryBtn = screen.getByRole("button", { name: /Inspect lib\/markdown\.ts and plan/ });
    expect(summaryBtn.querySelector("code")?.textContent).toBe("lib/markdown.ts");
    expect(summaryBtn).toHaveTextContent("plan");
    expect(summaryBtn.querySelectorAll("button")).toHaveLength(0);
  });
});

describe("commit addresses", () => {
  it("reads the hash from a host's commit address only", () => {
    expect(commitShaOf("https://github.com/acme/orbyn/commit/abcdef1")).toBe("abcdef1");
    expect(commitShaOf("https://gitlab.com/acme/orbyn/-/commit/ABCDEF1234/files?x=1")).toBe("ABCDEF1234");
    expect(commitShaOf("https://github.com/acme/orbyn/commit/abc")).toBeNull();
    expect(commitShaOf("https://github.com/acme/orbyn/tree/abcdef1")).toBeNull();
    expect(commitShaOf("http://github.com/acme/orbyn/commit/abcdef1")).toBeNull();
  });
});

describe("external links", () => {
  it("opens in a new tab with no opener", () => {
    render(<Markdown text="[docs](https://example.com/docs)" />);
    const link = screen.getByRole("link", { name: "docs" });
    expect(link).toHaveAttribute("target", "_blank");
    expect(link).toHaveAttribute("rel", "noreferrer noopener");
    expect(click(link)).toBe(false);
    expect(useUi.getState().previewRequest).toBeNull();
  });

  it("shows a pull request in the app when the person keeps pull links in the app", () => {
    render(<Markdown text={`[the fix](${pullHref})`} projectId="p-app" />);
    expect(click(screen.getByRole("link", { name: "the fix" }))).toBe(true);
    expect(parseRoute(window.location.hash)).toMatchObject({ name: "pulls", project: "p-app", number: 42 });
  });

  it("takes the project from the current thread when the prose has none", () => {
    render(<Markdown text={`[the fix](${pullHref})`} />);
    expect(click(screen.getByRole("link", { name: "the fix" }))).toBe(true);
    expect(parseRoute(window.location.hash)).toMatchObject({ name: "pulls", number: 42 });
  });

  it("leaves a pull request to the host when pull links stay outside the app or no project is known", () => {
    useUi.setState({ pullLinksInApp: false });
    const first = render(<Markdown text={`[the fix](${pullHref})`} projectId="p-app" />);
    expect(click(screen.getByRole("link", { name: "the fix" }))).toBe(false);
    first.unmount();
    useUi.setState({ pullLinksInApp: true });
    window.location.hash = "#/pulls";
    render(<Markdown text={`[the fix](${pullHref})`} />);
    expect(click(screen.getByRole("link", { name: "the fix" }))).toBe(false);
    expect(window.location.hash).toBe("#/pulls");
  });

  it("shows a commit this checkout has in the Diff surface", async () => {
    answerCommits([{ sha: "abcdef1234567890" }]);
    render(<Markdown text="[the commit](https://github.com/acme/orbyn/commit/abcdef1)" />);
    expect(click(screen.getByRole("link", { name: "the commit" }))).toBe(true);
    await waitFor(() => expect(useUi.getState().commitReveal?.sha).toBe("abcdef1234567890"));
    expect(useUi.getState().panelTab).toBe("diff");
    expect(open).not.toHaveBeenCalled();
  });

  it("sends a commit this checkout lacks to the host", async () => {
    answerCommits([{ sha: "1111111222" }]);
    render(<Markdown text="[the commit](https://github.com/acme/orbyn/commit/abcdef1)" />);
    click(screen.getByRole("link", { name: "the commit" }));
    await waitFor(() => expect(open).toHaveBeenCalledWith("https://github.com/acme/orbyn/commit/abcdef1", "_blank", "noopener,noreferrer"));
    expect(useUi.getState().commitReveal).toBeNull();
  });

  it("sends a commit to the host when the commits cannot be read", async () => {
    answerCommits("fail");
    render(<Markdown text="[the commit](https://github.com/acme/orbyn/commit/abcdef1)" />);
    click(screen.getByRole("link", { name: "the commit" }));
    await waitFor(() => expect(open).toHaveBeenCalledWith("https://github.com/acme/orbyn/commit/abcdef1", "_blank", "noopener,noreferrer"));
  });

  it("leaves a commit link to the browser outside a thread", () => {
    window.location.hash = "#/pulls";
    const fetchMock = answerCommits([]);
    render(<Markdown text="[the commit](https://github.com/acme/orbyn/commit/abcdef1)" />);
    expect(click(screen.getByRole("link", { name: "the commit" }))).toBe(false);
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("shows web pages in the in-app browser from a thread when the person chose it", () => {
    useUi.setState({ linkTarget: "in-app" });
    render(<Markdown text="[docs](https://example.com/docs) and [mail](mailto:ada@example.com)" />);
    expect(click(screen.getByRole("link", { name: "mail" }))).toBe(false);
    expect(useUi.getState().previewRequest).toBeNull();
    expect(click(screen.getByRole("link", { name: "docs" }))).toBe(true);
    expect(useUi.getState().previewRequest).toBe("https://example.com/docs");
    expect(useUi.getState().panelTab).toBe("browser");
  });

  it("keeps a web page in the browser away from a thread even when the in-app browser is chosen", () => {
    useUi.setState({ linkTarget: "in-app" });
    window.location.hash = "#/pulls";
    render(<Markdown text="[docs](https://example.com/docs)" />);
    expect(click(screen.getByRole("link", { name: "docs" }))).toBe(false);
    expect(useUi.getState().previewRequest).toBeNull();
  });

  it("keeps an unsafe destination as plain text", () => {
    render(<Markdown text="[click](javascript:alert(1))" />);
    expect(screen.queryByRole("link")).toBeNull();
    expect(screen.queryByRole("button")).toBeNull();
  });
});

describe("the link menu", () => {
  it("offers Open link and Copy link on a right click, and opens the link", async () => {
    const user = userEvent.setup();
    render(<Markdown text="[docs](https://example.com/docs)" />);
    fireEvent.contextMenu(screen.getByRole("link", { name: "docs" }), { clientX: 20, clientY: 30 });
    await user.click(await screen.findByRole("menuitem", { name: "Open link" }));
    expect(screen.queryByRole("menuitem", { name: "Open on the host" })).toBeNull();
    expect(open).toHaveBeenCalledWith("https://example.com/docs", "_blank", "noopener,noreferrer");
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
  });

  it("copies the address", async () => {
    const user = userEvent.setup();
    const writeText = vi.fn(async () => undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    render(<Markdown text="[docs](https://example.com/docs)" />);
    fireEvent.contextMenu(screen.getByRole("link", { name: "docs" }));
    await user.click(await screen.findByRole("menuitem", { name: "Copy link" }));
    expect(writeText).toHaveBeenCalledWith("https://example.com/docs");
  });

  it("copies nothing and does not fail when the browser has no clipboard", async () => {
    const user = userEvent.setup();
    Object.defineProperty(navigator, "clipboard", { value: undefined, configurable: true });
    render(<Markdown text="[docs](https://example.com/docs)" />);
    fireEvent.contextMenu(screen.getByRole("link", { name: "docs" }));
    await user.click(await screen.findByRole("menuitem", { name: "Copy link" }));
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
  });

  it("calls the open action of a pull request link Open on the host", async () => {
    const user = userEvent.setup();
    render(<Markdown text={`[the fix](${pullHref})`} projectId="p-app" />);
    fireEvent.contextMenu(screen.getByRole("link", { name: "the fix" }));
    await user.click(await screen.findByRole("menuitem", { name: "Open on the host" }));
    expect(open).toHaveBeenCalledWith(pullHref, "_blank", "noopener,noreferrer");
    expect(window.location.hash).toBe("#/threads/t-approval");
  });
});
