import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { EngineModels, EngineStatus, PullRequest, QueuedMessage, Run, SlashCommand, Thread, WireThreadEvent } from "../../../api/types";
import { runHandlers } from "../../../product/shell/shortcuts";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { useConnection } from "../../../product/state/connection";
import { useModelStore } from "../../../product/state/modelStore";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { emptyLog } from "../../../product/timeline/projection";
import type { ThreadItem } from "../../../product/timeline/types";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { engines as mockEngines } from "../../../../mock/fixtures";
import { Composer } from "./Composer";
import { MAX_PROMPT_CHARS, type ReviewChip, type TerminalChip } from "../../../product/composer/composerContext";
import { installComposerTransport, jsonResponse, type ComposerTransport } from "./support/composerTransport";

const thread: Thread = {
  id: "t1", project_id: "p", title: "Thread", engine: "claude", model: "opus", cwd: "/r",
  worktree: null, skill_profile: null, scratch: false, active_run: null, last_run_state: null, created_at: "", updated_at: "",
};
const run = { id: "r1" } as Run;
const steerFailed = (seq: number, prompt: string): WireThreadEvent => ({
  seq, thread_id: "t1", run_id: null, ts: "2026-01-01T00:00:00Z",
  event: { type: "CUSTOM", name: "steer.failed", value: { prompt } },
});
const box = () => screen.getByRole("textbox");
const terminalChip: TerminalChip = {
  id: "t-chip", kind: "terminal", title: "Terminal selection", output: "CONTEXT_SENTINEL", lineStart: 4, lineEnd: 5,
};
const withTerminalChip = () => useComposerChips.setState({ chips: { t1: [terminalChip] } });
const reviewChip: ReviewChip = {
  id: "review", kind: "review", path: "a.ts", line: 1, endLine: 2,
  comment: "original comment", excerpt: "captured\nsource", sourceRevision: "r", sourceCwd: "/r",
};
const steerEngine: EngineStatus = { ...mockEngines[0]!, capabilities: { ...mockEngines[0]!.capabilities, steer: true } };
const noSteerEngine: EngineStatus = { ...mockEngines[0]!, capabilities: { ...mockEngines[0]!.capabilities, steer: false } };

let transport: ComposerTransport;

beforeEach(() => {
  useComposerChips.setState({ chips: {}, reviewDrafts: {} });
  useModelStore.setState(useModelStore.getInitialState(), true);
  useUi.setState({ drafts: {} });
  useWorkspace.setState({ approvals: { data: [], error: null, loading: false } });
  transport = installComposerTransport({ threads: { t1: thread }, run });
});

function setup(over: Partial<Thread> = {}, engine: EngineStatus | null = null) {
  const current = { ...thread, ...over };
  transport.threads[current.id] = current;
  return render(<Composer thread={current} engine={engine} showContext />);
}

const sendPath = (mode: string) =>
  mode === "queue" ? "/api/threads/t1/queue" : mode === "steer" ? "/api/threads/t1/steer" : "/api/threads/t1/runs";

describe("Composer", () => {
  it.each(["send", "queue", "steer"])("keeps an unsaved review detail draft after late %s success", async (mode) => {
    const path = sendPath(mode);
    const pending = transport.defer("POST", path);
    useComposerChips.setState({ chips: { t1: [reviewChip] } });
    useUi.setState({ drafts: { t1: "sent" }, followUpBehavior: mode === "steer" ? "steer" : "queue" });
    setup(mode === "send" ? {} : { active_run: { ...run, state: "running" } as Run }, mode === "steer" ? steerEngine : null);
    await userEvent.type(box(), "{Enter}");
    await waitFor(() => expect(transport.requestsFor("POST", path)).toHaveLength(1));
    act(() => useComposerChips.getState().setReviewDraft("t1", { chipId: reviewChip.id, text: "unsaved edit" }));
    await act(async () => pending.resolveJson(mode === "send" ? run : mode === "steer" ? { state: "delivered" } : {}));
    expect(useComposerChips.getState().chips.t1).toEqual([reviewChip]);
    expect(screen.getByRole("textbox", { name: "Review comment" })).toHaveValue("unsaved edit");
  });

  it.each(["send", "queue", "steer"])("retains a same-ID edited review, new chips/text and another thread after late %s success", async (mode) => {
    const path = sendPath(mode);
    const pending = transport.defer("POST", path);
    useComposerChips.setState({ chips: { t1: [reviewChip, terminalChip], t2: [reviewChip] } });
    useUi.setState({ drafts: { t1: "sent", t2: "other" }, followUpBehavior: mode === "steer" ? "steer" : "queue" });
    setup(mode === "send" ? {} : { active_run: { ...run, state: "running" } as Run }, mode === "steer" ? steerEngine : null);
    await userEvent.type(box(), "{Enter}");
    await waitFor(() => expect(transport.requestsFor("POST", path)).toHaveLength(1));
    act(() => {
      useComposerChips.getState().update("t1", { ...reviewChip, comment: "edited during send" });
      useComposerChips.getState().add("t1", { ...terminalChip, id: "new-chip" });
      useUi.getState().setDraft("t1", "new text");
    });
    await act(async () => pending.resolveJson(mode === "send" ? run : mode === "steer" ? { state: "delivered" } : {}));
    await waitFor(() => expect(useComposerChips.getState().chips.t1?.map((chip) => chip.id)).toEqual(["review", "new-chip"]));
    expect(useComposerChips.getState().chips.t1?.[0]).toMatchObject({ comment: "edited during send" });
    expect(useComposerChips.getState().chips.t2).toEqual([reviewChip]);
    expect(useUi.getState().drafts).toMatchObject({ t1: "new text", t2: "other" });
  });

  it.each(["/compact", "/goal resume"])("keeps review context when %s cannot carry it", async (command) => {
    useComposerChips.setState({ chips: { t1: [reviewChip] } });
    setup();
    await userEvent.type(box(), `${command}{Enter}`);
    expect(await screen.findByRole("alert")).toHaveTextContent("Remove the review comments");
    expect(useComposerChips.getState().chips.t1).toEqual([reviewChip]);
    expect(box()).toHaveValue(command);
    expect(transport.requestsFor("POST", "/api/threads/t1/runs")).toHaveLength(0);
  });

  it("keeps review context after a failed send", async () => {
    transport.fail("POST", "/api/threads/t1/runs", 503, "offline", "offline");
    useComposerChips.setState({ chips: { t1: [reviewChip] } });
    setup();
    await userEvent.type(box(), "keep this{Enter}");
    await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("offline"));
    expect(useComposerChips.getState().chips.t1).toEqual([reviewChip]);
    expect(box()).toHaveValue("keep this");
  });

  it("sends a terminal selection as labelled rows before the typed draft", async () => {
    withTerminalChip();
    setup();
    await userEvent.type(box(), "explain{Enter}");
    await waitFor(() => expect(transport.requestsFor("POST", "/api/threads/t1/runs")).toHaveLength(1));
    expect(transport.lastRequest("POST", "/api/threads/t1/runs")?.body).toEqual({
      prompt: "Terminal selection lines 4–5\n```\nCONTEXT_SENTINEL\n```\n\nexplain",
    });
    await waitFor(() => expect(useComposerChips.getState().chips.t1).toEqual([]));
  });

  it.each(["/compact", "/goal resume"])("refuses %s while a terminal selection is attached", async (command) => {
    withTerminalChip();
    setup();
    await userEvent.type(box(), `${command}{Enter}`);
    expect(await screen.findByRole("alert")).toHaveTextContent("Remove the terminal context");
    expect(box()).toHaveValue(command);
    expect(useComposerChips.getState().chips.t1).toHaveLength(1);
    expect(transport.requestsFor("POST", "/api/threads/t1/runs")).toHaveLength(0);
    expect(transport.requestsFor("PATCH", "/api/threads/t1")).toHaveLength(0);
  });

  it("refuses a side chat, approval reply, or over-limit draft while a terminal selection is attached", async () => {
    withTerminalChip();
    const view = setup();
    await userEvent.type(box(), "/side explain{Enter}");
    expect(await screen.findByRole("alert")).toHaveTextContent("Open Side chat from the panel");
    expect(box()).toHaveValue("/side explain");
    expect(useComposerChips.getState().chips.t1).toHaveLength(1);

    useUi.setState({ drafts: { t1: "" } });
    useWorkspace.setState({
      approvals: {
        loading: false,
        error: null,
        data: [{
          id: "approval",
          thread_id: "t1",
          run_id: "r1",
          kind: "tool",
          summary: "Allow?",
          detail: {},
          state: "pending",
          decided_by: null,
          decided_at: null,
          via: null,
          created_at: "",
        }],
      },
    });
    await userEvent.type(box(), "redirect{Enter}");
    expect(await screen.findByRole("alert")).toHaveTextContent("before replying to an approval");
    expect(box()).toHaveValue("redirect");
    expect(useComposerChips.getState().chips.t1).toHaveLength(1);
    expect(transport.requestsFor("POST", "/api/approvals/approval/decide")).toHaveLength(0);

    view.unmount();
    useWorkspace.setState({ approvals: { data: [], error: null, loading: false } });
    useUi.setState({ drafts: { t1: "x".repeat(MAX_PROMPT_CHARS) } });
    setup();
    expect(await screen.findByRole("alert")).toHaveTextContent("characters over the 120,000 limit");
    expect(useComposerChips.getState().chips.t1).toHaveLength(1);
  });

  it("handles Shift+Enter, IME composition, Enter send, and per-thread draft persistence", async () => {
    const view = setup();
    await userEvent.type(box(), "a{Shift>}{Enter}{/Shift}b");
    expect(box()).toHaveValue("a\nb");
    expect(transport.requestsFor("POST", "/api/threads/t1/runs")).toHaveLength(0);

    fireEvent.keyDown(box(), { key: "Enter", isComposing: true });
    expect(transport.requestsFor("POST", "/api/threads/t1/runs")).toHaveLength(0);

    await userEvent.clear(box());
    await userEvent.type(box(), "hello{Enter}");
    await waitFor(() => expect(transport.requestsFor("POST", "/api/threads/t1/runs")).toHaveLength(1));
    expect(transport.lastRequest("POST", "/api/threads/t1/runs")?.body).toEqual({ prompt: "hello" });
    await waitFor(() => expect(box()).toHaveValue(""));
    expect(useThreadLogs.getState().prompts.t1).toEqual([{ runId: "r1", text: "hello" }]);

    act(() => {
      useUi.getState().setDraft("t1", "one");
      useUi.getState().setDraft("t2", "two");
    });
    expect(box()).toHaveValue("one");
    view.unmount();
    setup({ id: "t2" });
    expect(box()).toHaveValue("two");
  });

  it("restores the unsent editing range after leaving Chat for Code", async () => {
    const session = { ...thread, id: "mode-switch" };
    const view = render(<Composer thread={session} engine={null} showContext keepSession />);
    await userEvent.type(box(), "Review only this part");
    (box() as HTMLTextAreaElement).setSelectionRange(7, 11);
    view.unmount();
    render(<Composer thread={session} engine={null} showContext keepSession />);
    const restored = box() as HTMLTextAreaElement;
    expect(restored.value.slice(restored.selectionStart, restored.selectionEnd)).toBe("only");
  });

  it("keeps attached prompts queued and never steers a later message by shortcut", async () => {
    const first = { id: "q1", thread_id: "t1", prompt: "Read files", attachment_ids: ["file-a", "file-b"], held: false, created_at: "" };
    transport.queue = [first, { ...first, id: "q2", prompt: "Later", attachment_ids: [] }];
    const view = setup({ active_run: { ...run, state: "running" } as Run }, steerEngine);
    expect(await screen.findByRole("button", { name: "Add to the running turn: Later" })).toBeEnabled();
    expect(screen.queryByRole("button", { name: "Add to the running turn: Read files" })).toBeNull();
    expect(screen.getByRole("button", { name: "Send now: Read files" })).toBeEnabled();
    await act(async () => { expect(runHandlers("thread.steerQueuedMessage")).toBe(false); });
    expect(transport.requestsFor("POST", "/api/threads/t1/steer")).toHaveLength(0);
    expect(transport.requestsFor("DELETE", "/api/queue/q1")).toHaveLength(0);

    // Once the attached row leaves the queue, the same command works for the next text prompt.
    view.unmount();
    transport.queue.shift();
    setup({ active_run: { ...run, state: "running" } as Run }, steerEngine);
    await screen.findByRole("button", { name: "Add to the running turn: Later" });
    await act(async () => { expect(runHandlers("thread.steerQueuedMessage")).toBe(true); });
    expect(transport.requestsFor("DELETE", "/api/queue/q2")).toHaveLength(1);
    expect(transport.lastRequest("DELETE", "/api/queue/q2")?.search).toBe("?expected_prompt_sha256=73b6e48a1b552d112502d37a7b7870436efc5ea1de0bca58ccf12d6ae15d3a0c");
  });

  it("queues during an active run, steers when supported, and falls back to queue when unsupported", async () => {
    const view = setup({ active_run: { ...run, state: "running" } as Run });
    expect(screen.getByRole("button", { name: "Stop" })).toBeInTheDocument();
    await userEvent.type(box(), "later");
    expect(screen.getByRole("button", { name: "Queue" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Stop" })).toBeEnabled();
    await userEvent.keyboard("{Enter}");
    await waitFor(() => expect(transport.requestsFor("POST", "/api/threads/t1/queue")).toHaveLength(1));
    expect(transport.lastRequest("POST", "/api/threads/t1/queue")?.body).toEqual({ prompt: "later", attachment_ids: [] });
    expect(transport.requestsFor("POST", "/api/threads/t1/runs")).toHaveLength(0);
    await waitFor(() => expect(box()).toHaveValue(""));
    view.unmount();

    transport.queue = [{ id: "q1", thread_id: "t1", prompt: "also check tests", attachment_ids: [], held: false, created_at: "" }];
    const steerView = setup({ active_run: { ...run, state: "running" } as Run }, steerEngine);
    await userEvent.click(await screen.findByRole("button", { name: /^Add to the running turn/ }));
    await waitFor(() => expect(transport.requestsFor("POST", "/api/threads/t1/steer")).toHaveLength(1));
    expect(transport.lastRequest("POST", "/api/threads/t1/steer")?.body).toEqual({
      prompt: "also check tests",
      message_id: expect.any(String),
    });
    await waitFor(() => expect(transport.requestsFor("DELETE", "/api/queue/q1")).toHaveLength(1));
    expect(transport.lastRequest("DELETE", "/api/queue/q1")?.search).toBe("?expected_prompt_sha256=343a900f917644e301b570eefe35aa681bcb07151ca0b04f8acfe2e2c708db46");
    steerView.unmount();

    transport.queue = [];
    useUi.setState({ drafts: { t1: "follow up" }, followUpBehavior: "steer" });
    setup({ active_run: { ...run, state: "running" } as Run }, noSteerEngine);
    await userEvent.type(box(), "{Enter}");
    await waitFor(() => expect(transport.requestsFor("POST", "/api/threads/t1/queue")).toHaveLength(2));
    expect(transport.lastRequest("POST", "/api/threads/t1/queue")?.body).toEqual({ prompt: "follow up", attachment_ids: [] });
    expect(transport.requestsFor("POST", "/api/threads/t1/steer")).toHaveLength(1);
    useUi.setState({ followUpBehavior: "queue" });
  });

  it("returns a refused steer to the queue", async () => {
    setup({ active_run: { ...run, state: "running" } as Run });
    await waitFor(() => expect(transport.requestsFor("GET", "/api/threads/t1/queue").length).toBeGreaterThanOrEqual(1));
    const before = transport.requestsFor("GET", "/api/threads/t1/queue").length;
    act(() => useThreadLogs.setState({ logs: { t1: { ...emptyLog, lastSeq: 5 } }, queueVersion: {} }));
    const requeued: QueuedMessage = {
      id: "q2",
      thread_id: "t1",
      prompt: "keep this",
      attachment_ids: [],
      held: false,
      created_at: "",
    };
    transport.queue = [requeued];
    act(() => useThreadLogs.getState().ingest("t1", [steerFailed(6, "keep this")]));
    await waitFor(() => expect(transport.requestsFor("GET", "/api/threads/t1/queue")).toHaveLength(before + 1));
    expect(await screen.findByLabelText("Queued messages")).toHaveTextContent("keep this");
    expect(box()).toHaveValue("");
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("keeps the draft and explains a failed start, or routes to trust when folder_untrusted", async () => {
    transport.failOnce("POST", "/api/threads/t1/runs", 500, "internal", "Engine missing.");
    setup();
    await userEvent.type(box(), "keep me{Enter}");
    expect(await screen.findByRole("alert")).toHaveTextContent("Engine missing.");
    expect(box()).toHaveValue("keep me");

    transport.failOnce("POST", "/api/threads/t1/runs", 403, "folder_untrusted", "Trust it.");
    await userEvent.clear(box());
    await userEvent.type(box(), "go{Enter}");
    await waitFor(() => expect(window.location.hash).toBe("#/trust/p/t1"));
    expect(useUi.getState().drafts.t1).toBe("go");
  });

  it("completes $ skills, @ files, and / commands from the keyboard", async () => {
    transport.mentions = { skills: ["architect"], files: ["src/main.rs"], threads: [] };
    transport.commands = [{ name: "review", description: "Review the diff", source: "engine" } as SlashCommand];
    setup();

    await userEvent.type(box(), "use $ar");
    expect(await screen.findByRole("listbox", { name: "Suggestions" })).toBeInTheDocument();
    await userEvent.keyboard("{Enter}");
    expect(box()).toHaveValue("use $architect ");
    expect(transport.requestsFor("POST", "/api/threads/t1/runs")).toHaveLength(0);

    await userEvent.clear(box());
    await userEvent.type(box(), "@ma");
    await screen.findByRole("option", { name: "@src/main.rs" });
    expect(screen.getByText("ma", { selector: ".mention-name b" })).toBeInTheDocument();
    await userEvent.keyboard("{Tab}");
    expect(box()).toHaveValue("@src/main.rs ");

    await userEvent.clear(box());
    await userEvent.type(box(), "/re");
    await screen.findByRole("option", { name: /review/ });
    await userEvent.keyboard("{Enter}");
    expect(box()).toHaveValue("/review ");
  });

  it("x-chat-slash-none: hides no-match while matching, shows it when unmatched, and sends on Enter", async () => {
    transport.commands = [{ name: "review", description: "Review the diff", source: "engine" } as SlashCommand];
    setup();
    await userEvent.type(box(), "/");
    await screen.findByRole("option", { name: /review/ });
    expect(screen.queryByText(/No command called/)).toBeNull();
    await userEvent.type(box(), "re");
    await screen.findByRole("option", { name: /review/ });
    expect(screen.queryByText(/No command called/)).toBeNull();

    await userEvent.clear(box());
    await userEvent.type(box(), "/deploy");
    expect(await screen.findByText("No command called /deploy")).toBeInTheDocument();
    expect(screen.getByText("Press Enter to send it as text.")).toBeInTheDocument();
    expect(screen.queryByRole("listbox", { name: "Suggestions" })).toBeNull();
    await userEvent.keyboard("{Enter}");
    await waitFor(() => expect(transport.requestsFor("POST", "/api/threads/t1/runs")).toHaveLength(1));
    expect(transport.lastRequest("POST", "/api/threads/t1/runs")?.body).toEqual({ prompt: "/deploy" });
  });

  it("x-chat-mention: lists matching files then threads, six rows max, with match marked and Thread label", async () => {
    const files = ["auth/redirect.ts", "auth/redirect.test.ts", "web/redirect.tsx", "docs/redirect-1.md", "docs/redirect-2.md", "docs/redirect-3.md", "docs/redirect-4.md"];
    transport.mentions = { skills: [], files, threads: [{ id: "t9", title: "Redirect loop on logout" }] };
    setup();
    await userEvent.type(box(), "Also check @redir");
    const list = await screen.findByRole("listbox", { name: "Suggestions" });
    const rows = within(list).getAllByRole("option");
    expect(rows).toHaveLength(6);
    expect(rows.map((row) => row.querySelector(".mention-name")?.textContent)).toEqual([
      "@auth/redirect.ts", "@auth/redirect.test.ts", "@web/redirect.tsx", "@docs/redirect-1.md", "@docs/redirect-2.md", "@Redirect loop on logout",
    ]);
    expect(rows.map((row) => row.querySelector(".mention-name b")?.textContent?.toLowerCase())).toEqual(Array(6).fill("redir"));
    expect(rows.map((row) => row.querySelector(".mention-detail")?.textContent ?? null)).toEqual([null, null, null, null, null, "Thread"]);
    expect(rows[0]).toHaveAttribute("aria-selected", "true");
    await userEvent.keyboard("{Tab}");
    expect(box()).toHaveValue("Also check @auth/redirect.ts ");
  });

  it("x-chat-slash: typing filters commands with descriptions, first is selected, and Enter sends nothing", async () => {
    transport.commands = [
      { name: "review", description: "Review the changes", source: "engine" },
      { name: "resume", description: "Pick up an earlier thread", source: "engine" },
      { name: "rename", description: "Rename this thread", source: "engine" },
      { name: "init", description: "Set up the project", source: "engine" },
    ] as SlashCommand[];
    setup();
    await userEvent.type(box(), "/re");
    const list = await screen.findByRole("listbox", { name: "Suggestions" });
    await waitFor(() => expect(within(list).getAllByRole("option")).toHaveLength(3));
    const rows = within(list).getAllByRole("option");
    expect(rows.map((row) => row.querySelector(".mention-name")?.textContent)).toEqual(["/review", "/resume", "/rename"]);
    expect(rows.map((row) => row.querySelector(".mention-detail")?.textContent)).toEqual(["Review the changes", "Pick up an earlier thread", "Rename this thread"]);
    expect(rows[0]).toHaveAttribute("aria-selected", "true");
    await userEvent.keyboard("{Enter}");
    expect(box()).toHaveValue("/review ");
    expect(transport.requestsFor("POST", "/api/threads/t1/runs")).toHaveLength(0);
  });

  it("x-chat-mention-thread-chip: picks a thread chip, copies with toast, removes, and sends its block with the draft", async () => {
    vi.stubGlobal("ClipboardItem", undefined);
    const copied: string[] = [];
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText: async (text: string) => { copied.push(text); } },
      configurable: true,
    });
    try {
      useUi.setState({ toasts: [] });
      transport.mentions = { skills: [], files: [], threads: [{ id: "t9", title: "Redirect loop on logout" }] };
      setup();
      await userEvent.type(box(), "Also check @redir");
      await screen.findByRole("option", { name: /Redirect loop on logout/ });
      await userEvent.keyboard("{Enter}");
      expect(box()).toHaveValue("Also check ");
      expect(useComposerChips.getState().chips.t1?.[0]).toMatchObject({
        kind: "thread",
        threadId: "t9",
        title: "Redirect loop on logout",
      });
      expect(screen.getByTitle("Redirect loop on logout")).toBeInTheDocument();
      await userEvent.click(screen.getByRole("button", { name: "Copy thread chip" }));
      await waitFor(() => expect(useUi.getState().toasts.map((toast) => toast.text)).toContain("Chip copied"));
      expect(copied).toHaveLength(1);
      expect(copied[0]).toContain("Redirect loop on logout");
      await userEvent.click(screen.getByRole("button", { name: "Remove thread chip" }));
      expect(useComposerChips.getState().chips.t1).toHaveLength(0);
      expect(box()).toHaveValue("Also check ");

      transport.mentions = { skills: [], files: [], threads: [{ id: "t9", title: "Calendar feed token" }] };
      await userEvent.clear(box());
      await userEvent.type(box(), "also check @cal");
      await screen.findByRole("option", { name: /Calendar feed token/ });
      await userEvent.keyboard("{Enter}");
      expect(screen.getByTitle("Calendar feed token")).toBeInTheDocument();
      await userEvent.keyboard("{Enter}");
      await waitFor(() => expect(transport.requestsFor("POST", "/api/threads/t1/runs")).toHaveLength(1));
      expect(transport.lastRequest("POST", "/api/threads/t1/runs")?.body).toEqual({
        prompt: "Thread: [Calendar feed token](orbyn://thread/t9)\n\nalso check",
      });
      expect(useComposerChips.getState().chips.t1).toHaveLength(0);
    } finally {
      Object.defineProperty(navigator, "clipboard", { value: undefined, configurable: true });
    }
  });

  it("x-chat-streaming, x-phone-stream, x-side-streaming: Stop cancels the active main or side run", async () => {
    const mainView = setup({ active_run: { ...run, state: "running" } as Run });
    expect(screen.queryByRole("button", { name: "Send" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Stop" }));
    await waitFor(() => expect(transport.requestsFor("POST", "/api/runs/r1/cancel")).toHaveLength(1));
    mainView.unmount();

    const sideThread: Thread = { ...thread, id: "side1", active_run: { id: "side-run", state: "running" } as Run };
    transport.threads.side1 = sideThread;
    render(<Composer thread={sideThread} engine={null} showContext={false} side />);
    expect(screen.queryByRole("button", { name: "Send" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Stop" }));
    await waitFor(() => expect(transport.requestsFor("POST", "/api/runs/side-run/cancel")).toHaveLength(1));
  });

  it("x-chat-compacting: while the thread compacts the composer waits and says so", () => {
    const prompt: ThreadItem = { kind: "message", key: "u1", seq: 1, runId: "r1", ts: "", role: "user", text: "/compact", done: true };
    useThreadLogs.setState({ logs: { t1: { ...emptyLog, items: [prompt] } } });
    setup({ active_run: { ...run, state: "running" } as Run });
    expect(screen.getByPlaceholderText("Waiting for compact to finish")).toBeInTheDocument();
  });

  it("picks a pull request from # as a labelled chip, removes it, and sends its block with the draft", async () => {
    transport.pulls = [{ number: 77, title: "Tidy the docs", url: "https://github.com/o/r/pull/77" } as PullRequest];
    setup();
    await userEvent.type(box(), "see #7");
    await screen.findByRole("option", { name: /#77/ });
    await userEvent.keyboard("{Enter}");
    expect(box()).toHaveValue("see ");
    expect(useComposerChips.getState().chips.t1?.[0]).toMatchObject({
      kind: "pull",
      number: 77,
      title: "Tidy the docs",
      url: "https://github.com/o/r/pull/77",
    });
    expect(screen.getByTitle("#77 Tidy the docs")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Copy pull chip" })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Remove pull chip" }));
    expect(useComposerChips.getState().chips.t1).toHaveLength(0);
    expect(box()).toHaveValue("see ");
    await userEvent.type(box(), "#7");
    await screen.findByRole("option", { name: /#77/ });
    await userEvent.keyboard("{Enter}");
    await userEvent.keyboard("{Enter}");
    await waitFor(() => expect(transport.requestsFor("POST", "/api/threads/t1/runs")).toHaveLength(1));
    expect(transport.lastRequest("POST", "/api/threads/t1/runs")?.body).toEqual({
      prompt: "Pull request: [#77 Tidy the docs](https://github.com/o/r/pull/77)\n\nsee",
    });
    expect(useComposerChips.getState().chips.t1).toHaveLength(0);
  });

  it.each(["send", "queue", "failure", "steer"])("keeps new attachments during a pending %s", async (mode) => {
    const path = sendPath(mode);
    const pending = transport.defer("POST", path);
    useUi.setState({ followUpBehavior: mode === "steer" ? "steer" : "queue" });
    setup(mode === "queue" || mode === "steer" ? { active_run: { ...run, state: "running" } as Run } : {}, mode === "steer" ? steerEngine : null);
    const input = screen.getByLabelText("Attach files", { selector: "input" });
    await userEvent.upload(input, new File(["a"], "a.png"));
    await userEvent.type(box(), "look{Enter}");
    await waitFor(() => expect(transport.requestsFor("POST", path)).toHaveLength(1));
    if (mode !== "steer") {
      expect(transport.lastRequest("POST", path)?.body).toEqual({ prompt: "look", attachment_ids: ["a1"] });
    }
    await userEvent.upload(input, new File(["b"], "b.png"));
    await act(async () => {
      if (mode === "failure") pending.rejectNetwork("Offline");
      else pending.resolveJson(mode === "steer" ? { state: "delivered" } : run);
    });
    expect(screen.getByText("b.png")).toBeInTheDocument();
    if (mode === "failure" || mode === "steer") expect(screen.getByText("a.png")).toBeInTheDocument();
    else expect(screen.queryByText("a.png")).not.toBeInTheDocument();
    useUi.setState({ followUpBehavior: "queue" });
  });

  it("sends attachments with the run and reports upload failure", async () => {
    transport.handleOnce("POST", "/api/threads/t1/attachments", () => jsonResponse({ id: "a1", name: "a.png" }));
    transport.failOnce("POST", "/api/threads/t1/attachments", 413, "too_large", "Too large.");
    setup();
    const input = screen.getByLabelText("Attach files", { selector: "input" });
    await userEvent.upload(input, new File(["x"], "a.png"));
    expect(await screen.findByText("a.png")).toBeInTheDocument();
    await userEvent.upload(input, new File(["x"], "b.png"));
    expect(await screen.findByRole("alert")).toHaveTextContent("Too large.");
    await userEvent.type(box(), "look{Enter}");
    expect(transport.requestsFor("POST", "/api/threads/t1/runs")).toHaveLength(0);
    await userEvent.click(screen.getByRole("button", { name: "Remove b.png" }));
    await userEvent.type(box(), "{Enter}");
    await waitFor(() => expect(transport.requestsFor("POST", "/api/threads/t1/runs")).toHaveLength(1));
    expect(transport.lastRequest("POST", "/api/threads/t1/runs")?.body).toEqual({ prompt: "look", attachment_ids: ["a1"] });
  });

  it("holds the branch's place in a Git project, shows engine/model, and marks an Unmanaged engine", async () => {
    const project = { id: "p", name: "P", path: "/r", trusted: true, is_git: true, managed: false, scratch: false, created_at: "" };
    useWorkspace.setState({
      projects: { data: [project], error: null, loading: false },
      managed: { data: null, error: null, loading: true },
    });
    const first = render(<Composer thread={thread} engine={null} showContext />);
    expect(first.container.querySelector(".composer-context dl")?.children).toHaveLength(2);
    expect(first.container.querySelector(".composer-branch-pending")).toHaveAttribute("aria-hidden", "true");
    fireEvent.click(screen.getByRole("button", { name: "Composer actions" }));
    expect(screen.getByRole("menuitem", { name: /^Model/ })).toHaveTextContent("opus");
    first.unmount();

    const kiro = {
      id: "kiro",
      name: "Kiro",
      installed: true,
      capabilities: { managed: false, permission_modes: ["supervised"], approvals: false, skill_delivery: [] },
    } as unknown as EngineStatus;
    const kiroThread = { ...thread, engine: "kiro", model: "auto" } as Thread;
    const catalog: EngineModels = {
      favorites: [],
      engine: "kiro",
      source: "engine",
      checked_at: "fixture",
      error: null,
      fallback: false,
      models: [{ id: "auto", label: "Auto", description: null, is_default: true, custom: false, options: [] }],
      options: [],
      agents: [],
      output_styles: [],
    };
    useWorkspace.setState({
      managed: { data: null, error: null, loading: false },
      approvals: { data: [], error: null, loading: false },
      engines: { data: [kiro], error: null, loading: false },
    });
    useModelStore.setState({ byEngine: { kiro: catalog }, loading: {}, errors: {} });
    transport.threads[kiroThread.id] = kiroThread;
    transport.models.kiro = catalog;
    render(<Composer thread={kiroThread} engine={kiro} showContext />);
    fireEvent.click(screen.getByRole("button", { name: "Composer actions" }));
    const chip = await screen.findByRole("menuitem", { name: /^Model/ });
    expect(chip).toHaveTextContent("Auto");
    expect(within(chip).getByText("Unmanaged")).toBeVisible();
    expect(screen.getAllByText("Unmanaged").length).toBeGreaterThanOrEqual(2);
    expect(screen.getByText("Orbyn cannot ask before Kiro acts.")).toBeVisible();
    expect(screen.queryByRole("menuitem", { name: /^Permissions:/ })).toBeNull();
  });
});

describe("Composer while the Orbyn service is away", () => {
  afterEach(() => useConnection.setState({ serviceDown: false, restarting: false }));

  it.each([
    ["conn-service-down", { serviceDown: true, restarting: false }],
    ["conn-service-restart", { serviceDown: true, restarting: true }],
  ])("%s: keeps the draft, says sending waits for the Orbyn service, and Send is unavailable", (_name, state) => {
    useConnection.setState(state);
    useUi.setState({ drafts: { t1: "Fix the redirect" } });
    setup();
    expect(box()).toHaveValue("Fix the redirect");
    expect(box()).toHaveAttribute("placeholder", "Draft saved. Waiting for Orbyn.");
    expect(screen.getByRole("button", { name: "Send, unavailable" })).toBeDisabled();
  });

  it("reads the queue once on mount and reloads only when the active run changes", async () => {
    const view = setup();
    await waitFor(() => expect(transport.requestsFor("GET", "/api/threads/t1/queue")).toHaveLength(1));
    expect(transport.requestsFor("GET", "/api/threads/t1/commands")).toHaveLength(0);

    view.rerender(<Composer thread={{ ...thread, active_run: run }} engine={null} showContext />);
    await waitFor(() => expect(transport.requestsFor("GET", "/api/threads/t1/queue")).toHaveLength(2));
  });
});
