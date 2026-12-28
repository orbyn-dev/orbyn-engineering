import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Project, Thread } from "../../../../../api/types";
import type { MessageHit } from "../../../../../generated/MessageHit";
import type { ThreadItem } from "../../../../../product/timeline/types";
import { useUi } from "../../../../../product/state/ui";
import { useWorkspace } from "../../../../../product/state/workspace";
import { ExplainSearch } from "../ExplainSearch";

const at = "2026-12-16T10:00:00Z";

const thread = (over: Partial<Thread> = {}): Thread => ({
  id: "t-lead", project_id: "p-app", title: "Add approval timeout handling", engine: "claude", model: null,
  cwd: "/repo", worktree: null, skill_profile: null, active_run: null, last_run_state: null,
  created_at: at, updated_at: at, scratch: false, ...over,
});

const project = (id: string, name: string): Project => ({
  id, name, path: "/repo/" + id, trusted: true, is_git: true, created_at: at, managed: false, scratch: false,
});

const projects = [project("p-app", "orbyn-engineering-app"), project("p-site", "marketing-site")];
const threads = {
  "t-lead": thread({ id: "t-lead" }),
  "t-tools": thread({ id: "t-tools", title: "Tool call states" }),
  "t-site": thread({ id: "t-site", project_id: "p-site", title: "Push a preview of the pricing page" }),
};

const items: ThreadItem[] = [
  { kind: "message", key: "msg:r1:q1", seq: 1, ts: at, runId: "r1", role: "user", text: "The dialog opens on the trigger.", done: true },
  { kind: "message", key: "msg:r1:a1", seq: 2, ts: at, runId: "r1", role: "assistant", text: "Focus order audited.", done: true },
];

const hit = (over: Partial<MessageHit> = {}): MessageHit => ({
  thread_id: "t-tools", thread_title: "Tool call states", project_id: "p-app",
  message_id: "m-tools", seq: 4 as unknown as bigint, role: "assistant", ts: at,
  snippet: "Keyboard focus returns to the trigger after Escape.", ...over,
});

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });

interface Call { url: string; method: string }

let calls: Call[];
let searchHandler: (url: string) => Promise<Response> | Response;

const deferred = <T,>() => {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => { resolve = done; });
  return { promise, resolve };
};

beforeEach(() => {
  calls = [];
  window.location.hash = "#/threads/t-lead";
  searchHandler = () => json({ hits: [], words: [], too_short: false, truncated: false });
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    calls.push({ url, method });
    if (url.startsWith("/api/search/messages")) return searchHandler(url);
    return json({ code: "not_found", message: "Not found" }, 404);
  }));
  useWorkspace.setState({
    threads,
    missingThreads: {},
    projects: { data: projects, error: null, loading: false },
  });
  useUi.setState({ messageReveal: null, drafts: {} });
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  window.location.hash = "";
  useUi.setState({ messageReveal: null, drafts: {} });
});

const renderSearch = () => render(<ExplainSearch items={items} botName="U2 · Builder" entries={[]} />);

describe("ExplainSearch all chats", () => {
  it("keeps This worker as the default loaded-transcript scope and never calls the cross-chat search", async () => {
    const user = userEvent.setup();
    renderSearch();
    expect(screen.getByRole("radio", { name: "This worker" })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByRole("radio", { name: "All chats" })).toHaveAttribute("aria-checked", "false");
    expect(screen.getByText(/Scope: this worker/)).toBeInTheDocument();
    const input = screen.getByRole("searchbox", { name: /Search U2 · Builder's loaded transcript/ });
    await user.type(input, "dialog{Enter}");
    expect(await screen.findByText(/1 result in the loaded transcript/)).toBeInTheDocument();
    expect(screen.getByText(/dialog opens on the trigger/)).toBeInTheDocument();
    expect(screen.queryByRole("list", { name: "All chats search results" })).toBeNull();
    expect(calls).toHaveLength(0);
  });

  it("searches all chats with the service, shows project/thread context, highlights matched words and notes the first-N cap", async () => {
    const user = userEvent.setup();
    searchHandler = () => json({
      hits: [
        hit({ thread_id: "t-tools", thread_title: "Tool call states", project_id: "p-app", message_id: "m-tools" }),
        hit({ thread_id: "t-site", thread_title: "Push a preview of the pricing page", project_id: "p-site", message_id: "m-site", snippet: "Check the keyboard path and Escape on the preview." }),
        hit({ thread_id: "t-archived", thread_title: "Archived chat", project_id: "p-app", message_id: "m-arch", snippet: "Old keyboard notes." }),
      ],
      words: ["keyboard", "escape"], too_short: false, truncated: true,
    });
    renderSearch();
    await user.click(screen.getByRole("radio", { name: "All chats" }));
    expect(screen.getByText(/Scope: all chats/)).toBeInTheDocument();
    expect(calls).toHaveLength(0);
    await user.type(screen.getByRole("searchbox", { name: "Search all chats" }), "keyboard escape{Enter}");
    await waitFor(() => expect(calls).toHaveLength(1));
    expect(calls[0]).toEqual({ url: "/api/search/messages?q=keyboard%20escape&limit=20", method: "GET" });
    expect(await screen.findByText("Showing first 3 matches across chats · more matched or too many chats to read them all; narrow the search.")).toBeInTheDocument();

    const list = screen.getByRole("list", { name: "All chats search results" });
    const rows = within(list).getAllByRole("listitem");
    expect(rows).toHaveLength(3);
    const toolsRow = rows[0]!;
    expect(within(toolsRow).getByText("Tool call states")).toBeInTheDocument();
    expect(within(toolsRow).getByText("orbyn-engineering-app")).toBeInTheDocument();
    expect(within(toolsRow).getByText("Keyboard").tagName).toBe("MARK");
    expect(within(toolsRow).getByText("Escape").tagName).toBe("MARK");
    expect(within(toolsRow).getByText(/returns to the trigger after/)).toBeInTheDocument();
    expect(within(toolsRow).getByRole("button", { name: "Open thread: Tool call states" })).toBeInTheDocument();

    const siteRow = rows[1]!;
    expect(within(siteRow).getByText("Push a preview of the pricing page")).toBeInTheDocument();
    expect(within(siteRow).getByText("marketing-site · Other project")).toBeInTheDocument();
    expect(within(siteRow).getByRole("button", { name: "Open thread: Push a preview of the pricing page" })).toBeInTheDocument();

    const archivedRow = rows[2]!;
    expect(within(archivedRow).getByText("Archived chat")).toBeInTheDocument();
    expect(within(archivedRow).getByText("orbyn-engineering-app · Chat unavailable in this workspace")).toBeInTheDocument();
    expect(within(archivedRow).getByText("Unavailable")).toBeInTheDocument();
    expect(within(archivedRow).queryByRole("button", { name: /Open thread/ })).toBeNull();
    expect(screen.getByText(/up to 20 at a time/)).toBeInTheDocument();
    expect(screen.getByText(/nothing is sent or started/)).toBeInTheDocument();
  });

  it("opens a matched chat at its message through the existing reveal and thread navigation, including another project, never sending", async () => {
    const user = userEvent.setup();
    useUi.setState({ drafts: { "t-lead": "my draft stays" } });
    searchHandler = () => json({
      hits: [
        hit({ thread_id: "t-tools", thread_title: "Tool call states", project_id: "p-app", message_id: "m-tools", snippet: "Keyboard focus." }),
        hit({ thread_id: "t-site", thread_title: "Push a preview of the pricing page", project_id: "p-site", message_id: "m-site", snippet: "Keyboard path." }),
      ],
      words: ["keyboard"], too_short: false, truncated: false,
    });
    renderSearch();
    await user.click(screen.getByRole("radio", { name: "All chats" }));
    await user.type(screen.getByRole("searchbox", { name: "Search all chats" }), "keyboard{Enter}");
    expect(await screen.findByText("2 matches across chats.")).toBeInTheDocument();

    const siteRow = screen.getByText("Push a preview of the pricing page").closest("li") as HTMLElement;
    await user.click(within(siteRow).getByRole("button", { name: "Open thread: Push a preview of the pricing page" }));
    expect(useUi.getState().messageReveal).toEqual({ threadId: "t-site", messageId: "m-site" });
    expect(window.location.hash).toBe("#/threads/t-site");
    expect(useUi.getState().drafts["t-lead"]).toBe("my draft stays");

    const toolsRow = screen.getByText("Tool call states").closest("li") as HTMLElement;
    await user.click(within(toolsRow).getByRole("button", { name: "Open thread: Tool call states" }));
    expect(useUi.getState().messageReveal).toEqual({ threadId: "t-tools", messageId: "m-tools" });
    expect(window.location.hash).toBe("#/threads/t-tools");
    expect(useUi.getState().drafts["t-lead"]).toBe("my draft stays");
    expect(calls).toEqual([{ url: "/api/search/messages?q=keyboard&limit=20", method: "GET" }]);
  });

  it("shows honest loading, empty, too-short and error states, retries on request and invents no rows", async () => {
    const user = userEvent.setup();
    const answer = deferred<Response>();
    searchHandler = () => answer.promise;
    renderSearch();
    await user.click(screen.getByRole("radio", { name: "All chats" }));
    const input = screen.getByRole("searchbox", { name: "Search all chats" });
    await user.type(input, "keyboard{Enter}");
    expect(await screen.findByText("Searching chats…")).toBeInTheDocument();
    expect(screen.queryByRole("list", { name: "All chats search results" })).toBeNull();
    answer.resolve(json({ hits: [], words: ["keyboard"], too_short: false, truncated: false }));
    expect(await screen.findByText("No matches across chats.")).toBeInTheDocument();
    expect(screen.queryByRole("list", { name: "All chats search results" })).toBeNull();

    searchHandler = () => json({ hits: [], words: ["a"], too_short: true, truncated: false });
    await user.clear(input);
    await user.type(input, "a{Enter}");
    expect(await screen.findByText("No word was long enough to search for. Enter a longer word to search across chats.")).toBeInTheDocument();
    expect(screen.queryByRole("list", { name: "All chats search results" })).toBeNull();

    searchHandler = () => json({ code: "internal_error", message: "Search is unavailable." }, 500);
    await user.clear(input);
    await user.type(input, "keyboard{Enter}");
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Couldn't search chats · Search is unavailable. This worker search still works.");
    expect(screen.queryByRole("list", { name: "All chats search results" })).toBeNull();
    expect(screen.queryByText("Searching chats…")).toBeNull();

    searchHandler = () => json({ hits: [hit({ thread_title: "Recovered chat", message_id: "m-recovered" })], words: ["keyboard"], too_short: false, truncated: false });
    await user.click(within(alert).getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("Recovered chat")).toBeInTheDocument();
    expect(await screen.findByText("1 match across chats.")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).toBeNull();

    // The loaded-transcript scope still works and sends no further cross-chat request.
    const callsBefore = calls.length;
    await user.click(screen.getByRole("radio", { name: "This worker" }));
    const workerInput = screen.getByRole("searchbox", { name: /Search U2 · Builder's loaded transcript/ });
    await user.clear(workerInput);
    await user.type(workerInput, "dialog{Enter}");
    expect(await screen.findByText(/1 result in the loaded transcript/)).toBeInTheDocument();
    expect(calls).toHaveLength(callsBefore);
  });

  it("ignores a late answer from an earlier query when a newer query is submitted", async () => {
    const user = userEvent.setup();
    const first = deferred<Response>();
    const second = deferred<Response>();
    searchHandler = (url) => (url.includes("q=first") ? first.promise : second.promise);
    renderSearch();
    await user.click(screen.getByRole("radio", { name: "All chats" }));
    const input = screen.getByRole("searchbox", { name: "Search all chats" });
    await user.type(input, "first{Enter}");
    await waitFor(() => expect(calls).toHaveLength(1));
    expect(screen.getByText("Searching chats…")).toBeInTheDocument();

    await user.clear(input);
    await user.type(input, "second{Enter}");
    await waitFor(() => expect(calls).toHaveLength(2));
    second.resolve(json({ hits: [hit({ thread_title: "Second query match", message_id: "m-2", snippet: "Second keyboard answer." })], words: ["keyboard"], too_short: false, truncated: false }));
    expect(await screen.findByText("Second query match")).toBeInTheDocument();
    expect(screen.getByText("1 match across chats.")).toBeInTheDocument();

    // The first request answers after the second query is already showing; it must be ignored.
    first.resolve(json({ hits: [hit({ thread_id: "t-site", thread_title: "First query match", project_id: "p-site", message_id: "m-1", snippet: "First keyboard answer." })], words: ["keyboard"], too_short: false, truncated: false }));
    await waitFor(() => expect(screen.queryByText("First query match")).toBeNull());
    expect(screen.getByText("Second query match")).toBeInTheDocument();
    expect(screen.getByText("1 match across chats.")).toBeInTheDocument();
    expect(calls.map((call) => call.url)).toEqual([
      "/api/search/messages?q=first&limit=20",
      "/api/search/messages?q=second&limit=20",
    ]);
  });

  it("navigates search scope radiogroup with roving tabIndex and Arrow/Home/End keys", async () => {
    const user = userEvent.setup();
    renderSearch();

    const worker = screen.getByRole("radio", { name: "This worker" });
    const all = screen.getByRole("radio", { name: "All chats" });
    expect(worker).toHaveAttribute("tabindex", "0");
    expect(all).toHaveAttribute("tabindex", "-1");

    worker.focus();
    await user.keyboard("{ArrowRight}");
    expect(all).toHaveFocus();
    expect(all).toHaveAttribute("aria-checked", "true");
    expect(all).toHaveAttribute("tabindex", "0");
    expect(worker).toHaveAttribute("tabindex", "-1");

    await user.keyboard("{Home}");
    expect(worker).toHaveFocus();
    expect(worker).toHaveAttribute("aria-checked", "true");

    await user.keyboard("{End}");
    expect(all).toHaveFocus();
    expect(all).toHaveAttribute("aria-checked", "true");
  });
});
