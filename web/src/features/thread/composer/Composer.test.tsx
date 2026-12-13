import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure, api } from "../../../api/client";
import { pullsApi } from "../../../api/pulls";
import type {
  EngineModels,
  EngineStatus,
  PullRequest,
  QueuedMessage,
  Run,
  SlashCommand,
  Thread,
  WireThreadEvent,
} from "../../../api/types";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { useConnection } from "../../../product/state/connection";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { emptyLog } from "../../../product/timeline/projection";
import type { ThreadItem } from "../../../product/timeline/types";
import { useModelStore } from "../../../product/state/modelStore";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { engines as mockEngines } from "../../../../mock/fixtures";
import { Composer } from "./Composer";
import { MAX_PROMPT_CHARS, type ReviewChip, type TerminalChip } from "../../../product/composer/composerContext";

const thread: Thread = {
  id: "t1",
  project_id: "p",
  title: "Thread",
  engine: "claude",
  model: "opus",
  cwd: "/r",
  worktree: null,
  skill_profile: null,
  scratch: false,
  active_run: null,
  last_run_state: null,
  created_at: "",
  updated_at: "",
};

const run = { id: "r1" } as Run;
/** The service's own event when the engine refused a steer mid-turn and requeued its text. */
const steerFailed = (seq: number, prompt: string): WireThreadEvent => ({
  seq,
  thread_id: "t1",
  run_id: null,
  ts: "2026-01-01T00:00:00Z",
  event: { type: "CUSTOM", name: "steer.failed", value: { prompt } },
});
const box = () => screen.getByRole("textbox");
const terminalChip: TerminalChip = {
  id: "t-chip",
  kind: "terminal",
  title: "Terminal selection",
  output: "CONTEXT_SENTINEL",
  lineStart: 4,
  lineEnd: 5,
};
const withTerminalChip = () => useComposerChips.setState({ chips: { t1: [terminalChip] } });
const reviewChip: ReviewChip = { id: "review", kind: "review", path: "a.ts", line: 1, endLine: 2,
  comment: "original comment", excerpt: "captured\nsource", sourceRevision: "r", sourceCwd: "/r" };

beforeEach(() => {
  useComposerChips.setState({ chips: {}, reviewDrafts: {} });
  useUi.setState({ drafts: {} });
  useWorkspace.setState({ approvals: { data: [], error: null, loading: false } });
});

const steerEngine: EngineStatus = {
  ...mockEngines[0]!,
  capabilities: { ...mockEngines[0]!.capabilities, steer: true },
};
const noSteerEngine: EngineStatus = {
  ...mockEngines[0]!,
  capabilities: { ...mockEngines[0]!.capabilities, steer: false },
};

function setup(over: Partial<Thread> = {}, engine: EngineStatus | null = null) {
  vi.spyOn(api, "thread").mockResolvedValue(thread);
  if (!vi.isMockFunction(api.queue)) vi.spyOn(api, "queue").mockResolvedValue([]);
  return render(<Composer thread={{ ...thread, ...over }} engine={engine} showContext />);
}

describe("Composer", () => {
  it.each(["send", "queue", "steer"])("keeps an unsaved review detail draft after late %s success", async (mode) => {
    let resolve!: (value: never) => void;
    const pending = new Promise<never>((done) => { resolve = done; });
    const start = vi.spyOn(api, "startRun").mockReturnValue(pending);
    const enqueue = vi.spyOn(api, "enqueue").mockReturnValue(pending);
    const steer = vi.spyOn(api, "steer").mockReturnValue(pending);
    useComposerChips.setState({ chips: { t1: [reviewChip] } });
    useUi.setState({ drafts: { t1: "sent" }, followUpBehavior: mode === "steer" ? "steer" : "queue" });
    setup(mode === "send" ? {} : { active_run: { ...run, state: "running" } as Run }, mode === "steer" ? steerEngine : null);
    await userEvent.type(box(), "{Enter}");
    await waitFor(() => expect(mode === "send" ? start : mode === "queue" ? enqueue : steer).toHaveBeenCalled());
    act(() => useComposerChips.getState().setReviewDraft("t1", { chipId: reviewChip.id, text: "unsaved edit" }));
    await act(async () => resolve((mode === "send" ? run : mode === "steer" ? { state: "delivered" } : {}) as never));
    expect(useComposerChips.getState().chips.t1).toEqual([reviewChip]);
    expect(screen.getByRole("textbox", { name: "Review comment" })).toHaveValue("unsaved edit");
    start.mockRestore(); enqueue.mockRestore(); steer.mockRestore();
  });
  it.each(["send", "queue", "steer"])("retains a same-ID edited review, new chips/text and another thread after late %s success", async (mode) => {
    let resolve!: (value: never) => void;
    const pending = new Promise<never>((done) => { resolve = done; });
    const start = vi.spyOn(api, "startRun").mockReturnValue(pending);
    const enqueue = vi.spyOn(api, "enqueue").mockReturnValue(pending);
    const steer = vi.spyOn(api, "steer").mockReturnValue(pending);
    useComposerChips.setState({ chips: { t1: [reviewChip, terminalChip], t2: [reviewChip] } });
    useUi.setState({ drafts: { t1: "sent", t2: "other" }, followUpBehavior: mode === "steer" ? "steer" : "queue" });
    setup(mode === "send" ? {} : { active_run: { ...run, state: "running" } as Run }, mode === "steer" ? steerEngine : null);
    await userEvent.type(box(), "{Enter}");
    await waitFor(() => expect(mode === "send" ? start : mode === "queue" ? enqueue : steer).toHaveBeenCalled());
    act(() => {
      useComposerChips.getState().update("t1", { ...reviewChip, comment: "edited during send" });
      useComposerChips.getState().add("t1", { ...terminalChip, id: "new-chip" });
      useUi.getState().setDraft("t1", "new text");
    });
    await act(async () => resolve((mode === "send" ? run : mode === "steer" ? { state: "delivered" } : {}) as never));
    await waitFor(() => expect(useComposerChips.getState().chips.t1?.map((chip) => chip.id)).toEqual(["review", "new-chip"]));
    expect(useComposerChips.getState().chips.t1?.[0]).toMatchObject({ comment: "edited during send" });
    expect(useComposerChips.getState().chips.t2).toEqual([reviewChip]);
    expect(useUi.getState().drafts).toMatchObject({ t1: "new text", t2: "other" });
    start.mockRestore(); enqueue.mockRestore(); steer.mockRestore();
  });

  it.each(["/compact", "/goal resume", "/side explain"])("keeps review context when %s cannot carry it", async (command) => {
    const start = vi.spyOn(api, "startRun").mockResolvedValue(run);
    useComposerChips.setState({ chips: { t1: [reviewChip] } });
    setup();
    await userEvent.type(box(), `${command}{Enter}`);
    expect(await screen.findByRole("alert")).toHaveTextContent("Remove the review comments");
    expect(useComposerChips.getState().chips.t1).toEqual([reviewChip]);
    expect(box()).toHaveValue(command);
    expect(start).not.toHaveBeenCalled();
    start.mockRestore();
  });

  it("keeps review context after a failed send", async () => {
    const start = vi.spyOn(api, "startRun").mockRejectedValue(new ApiFailure("offline", "offline", 503));
    useComposerChips.setState({ chips: { t1: [reviewChip] } });
    setup();
    await userEvent.type(box(), "keep this{Enter}");
    await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("offline"));
    expect(useComposerChips.getState().chips.t1).toEqual([reviewChip]);
    expect(box()).toHaveValue("keep this");
    start.mockRestore();
  });
  it("sends a terminal selection as labelled rows before the typed draft", async () => {
    const start = vi.spyOn(api, "startRun").mockResolvedValue(run);
    withTerminalChip();
    setup();
    await userEvent.type(box(), "explain{Enter}");
    await waitFor(() =>
      expect(start).toHaveBeenCalledWith(
        "t1",
        "Terminal selection lines 4–5\n```\nCONTEXT_SENTINEL\n```\n\nexplain",
        [],
      ),
    );
    await waitFor(() => expect(useComposerChips.getState().chips.t1).toEqual([]));
    start.mockRestore();
  });

  it.each(["/compact", "/goal resume"])('refuses %s while a terminal selection is attached', async (command) => {
    const start = vi.spyOn(api, "startRun").mockResolvedValue(run);
    const patch = vi.spyOn(api, "patchThread").mockResolvedValue(thread);
    withTerminalChip();
    setup();
    await userEvent.type(box(), `${command}{Enter}`);
    expect(await screen.findByRole("alert")).toHaveTextContent("Remove the terminal context");
    expect(box()).toHaveValue(command);
    expect(useComposerChips.getState().chips.t1).toHaveLength(1);
    expect(start).not.toHaveBeenCalled();
    expect(patch).not.toHaveBeenCalled();
    start.mockRestore();
    patch.mockRestore();
  });

  it("refuses a side chat while a terminal selection is attached", async () => {
    withTerminalChip();
    setup();
    await userEvent.type(box(), "/side explain{Enter}");
    expect(await screen.findByRole("alert")).toHaveTextContent("Side chats take text only");
    expect(box()).toHaveValue("/side explain");
    expect(useComposerChips.getState().chips.t1).toHaveLength(1);
  });

  it("refuses a terminal selection on an approval reply without deciding it", async () => {
    const decide = vi.spyOn(api, "decideApproval");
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
    withTerminalChip();
    setup();
    await userEvent.type(box(), "redirect{Enter}");
    expect(await screen.findByRole("alert")).toHaveTextContent("before replying to an approval");
    expect(box()).toHaveValue("redirect");
    expect(useComposerChips.getState().chips.t1).toHaveLength(1);
    expect(decide).not.toHaveBeenCalled();
    decide.mockRestore();
  });

  it("counts the chip block against the message limit", async () => {
    withTerminalChip();
    useUi.setState({ drafts: { t1: "x".repeat(MAX_PROMPT_CHARS) } });
    setup();
    expect(await screen.findByRole("alert")).toHaveTextContent("characters over the 120,000 limit");
    expect(useComposerChips.getState().chips.t1).toHaveLength(1);
  });

  it("sends on Enter, clears the draft and records the prompt", async () => {
    const start = vi.spyOn(api, "startRun").mockResolvedValue(run);
    setup();
    await userEvent.type(box(), "hello{Enter}");
    expect(start).toHaveBeenCalledExactlyOnceWith("t1", "hello", []);
    expect(start.mock.calls[0]).toHaveLength(3);
    await waitFor(() => expect(box()).toHaveValue(""));
    expect(useThreadLogs.getState().prompts.t1).toEqual([{ runId: "r1", text: "hello" }]);
    start.mockRestore();
  });

  it("adds a line on Shift+Enter", async () => {
    const start = vi.spyOn(api, "startRun").mockResolvedValue(run);
    setup();
    await userEvent.type(box(), "a{Shift>}{Enter}{/Shift}b");
    expect(box()).toHaveValue("a\nb");
    expect(start).not.toHaveBeenCalled();
    start.mockRestore();
  });

  it("does not send while an IME composition is confirming", () => {
    const start = vi.spyOn(api, "startRun").mockResolvedValue(run);
    useUi.getState().setDraft("t1", "text");
    setup();
    fireEvent.keyDown(box(), { key: "Enter", isComposing: true });
    expect(start).not.toHaveBeenCalled();
    start.mockRestore();
  });

  it("keeps drafts per thread and across a remount", () => {
    useUi.getState().setDraft("t1", "one");
    useUi.getState().setDraft("t2", "two");
    const view = setup();
    expect(box()).toHaveValue("one");
    view.unmount();
    setup({ id: "t2" });
    expect(box()).toHaveValue("two");
  });

  it("queues a message during an active run instead of starting one", async () => {
    const start = vi.spyOn(api, "startRun").mockResolvedValue(run);
    const enqueue = vi.spyOn(api, "enqueue").mockResolvedValue({ id: "q1" } as never);
    setup({ active_run: { ...run, state: "running" } as Run });
    expect(screen.getByRole("button", { name: "Stop" })).toBeInTheDocument();
    await userEvent.type(box(), "later{Enter}");
    await waitFor(() => expect(enqueue).toHaveBeenCalledWith("t1", "later", []));
    expect(start).not.toHaveBeenCalled();
    await waitFor(() => expect(box()).toHaveValue(""));
    start.mockRestore();
    enqueue.mockRestore();
  });

  it("offers steer, send now and remove on a queued message", async () => {
    const queue = vi.spyOn(api, "queue").mockResolvedValue([
      { id: "q1", thread_id: "t1", prompt: "also check tests", attachment_ids: [], held: false, created_at: "" },
    ]);
    const steer = vi
      .spyOn(api, "steer")
      .mockResolvedValue({ message_id: "steer-message", state: "delivered" });
    const remove = vi.spyOn(api, "removeQueued").mockResolvedValue();
    setup({ active_run: { ...run, state: "running" } as Run }, steerEngine);
    await userEvent.click(await screen.findByRole("button", { name: /^Add to the running turn/ }));
    await waitFor(() => expect(steer).toHaveBeenCalledWith("t1", "also check tests", expect.any(String)));
    await waitFor(() => expect(remove).toHaveBeenCalledWith("q1"));
    queue.mockRestore();
    steer.mockRestore();
    remove.mockRestore();
  });

  it("queues normally instead of steering when engine.capabilities.steer is false", async () => {
    const enqueue = vi.spyOn(api, "enqueue").mockResolvedValue({} as never);
    const steer = vi.spyOn(api, "steer").mockResolvedValue({ message_id: "m", state: "delivered" });
    useUi.setState({ drafts: { t1: "follow up" }, followUpBehavior: "steer" });
    setup({ active_run: { ...run, state: "running" } as Run }, noSteerEngine);
    await userEvent.type(box(), "{Enter}");
    await waitFor(() => expect(enqueue).toHaveBeenCalledWith("t1", "follow up", []));
    expect(steer).not.toHaveBeenCalled();
    enqueue.mockRestore();
    steer.mockRestore();
    useUi.setState({ followUpBehavior: "queue" });
  });

  it("returns a refused steer to the queue", async () => {
    const queue = vi.spyOn(api, "queue").mockResolvedValue([]);
    setup({ active_run: { ...run, state: "running" } as Run });
    await waitFor(() => expect(queue).toHaveBeenCalled());
    const before = queue.mock.calls.length;
    // The thread's log is already being followed, so the refusal is news rather than a replay.
    act(() => useThreadLogs.setState({ logs: { t1: { ...emptyLog, lastSeq: 5 } }, queueVersion: {} }));
    const requeued: QueuedMessage = {
      id: "q2", thread_id: "t1", prompt: "keep this", attachment_ids: [], held: false, created_at: "",
    };
    queue.mockResolvedValue([requeued]);
    act(() => useThreadLogs.getState().ingest("t1", [steerFailed(6, "keep this")]));
    // One reload, so the queued strip the service now answers with is drawn.
    await waitFor(() => expect(queue).toHaveBeenCalledTimes(before + 1));
    expect(await screen.findByLabelText("Queued messages")).toHaveTextContent("keep this");
    // Nothing else moves: the draft is untouched and no error is raised.
    expect(box()).toHaveValue("");
    expect(screen.queryByRole("alert")).toBeNull();
    queue.mockRestore();
  });

  it("keeps the draft and explains a failed start", async () => {
    const start = vi
      .spyOn(api, "startRun")
      .mockRejectedValue(new ApiFailure("internal", "Engine missing.", 500));
    setup();
    await userEvent.type(box(), "keep me{Enter}");
    expect(await screen.findByRole("alert")).toHaveTextContent("Engine missing.");
    expect(box()).toHaveValue("keep me");
    start.mockRestore();
  });

  it("goes to the trust step when the folder is refused, keeping the draft", async () => {
    const start = vi
      .spyOn(api, "startRun")
      .mockRejectedValue(new ApiFailure("folder_untrusted", "Trust it.", 403));
    setup();
    await userEvent.type(box(), "go{Enter}");
    await waitFor(() => expect(window.location.hash).toBe("#/trust/p/t1"));
    expect(useUi.getState().drafts.t1).toBe("go");
    start.mockRestore();
  });

  it("completes a $ skill from the keyboard", async () => {
    const mentions = vi.spyOn(api, "mentions").mockResolvedValue({ skills: ["architect"], files: [], threads: [] });
    const start = vi.spyOn(api, "startRun").mockResolvedValue(run);
    setup();
    await userEvent.type(box(), "use $ar");
    expect(await screen.findByRole("listbox", { name: "Suggestions" })).toBeInTheDocument();
    await userEvent.keyboard("{Enter}");
    expect(box()).toHaveValue("use $architect ");
    expect(start).not.toHaveBeenCalled();
    mentions.mockRestore();
    start.mockRestore();
  });

  it("completes @ files and / commands", async () => {
    const mentions = vi.spyOn(api, "mentions").mockResolvedValue({ skills: [], files: ["src/main.rs"], threads: [] });
    const commands = vi.spyOn(api, "commands").mockResolvedValue([{ name: "review", description: "Review the diff", source: "engine" } as SlashCommand]);
    setup();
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
    mentions.mockRestore();
    commands.mockRestore();
  });

  // x-chat-slash-none: a / name that matches nothing says so and Enter still sends it as text.
  it("x-chat-slash-none: says no command matched and sends it as text on Enter", async () => {
    const mentions = vi.spyOn(api, "mentions").mockResolvedValue({ skills: [], files: [], threads: [] });
    const commands = vi.spyOn(api, "commands").mockResolvedValue([{ name: "review", description: "Review the diff", source: "engine" } as SlashCommand]);
    const start = vi.spyOn(api, "startRun").mockResolvedValue(run);
    setup();
    await userEvent.type(box(), "/deploy");
    expect(await screen.findByText("No command called /deploy")).toBeInTheDocument();
    expect(screen.getByText("Press Enter to send it as text.")).toBeInTheDocument();
    expect(screen.queryByRole("listbox", { name: "Suggestions" })).toBeNull();
    await userEvent.keyboard("{Enter}");
    await waitFor(() => expect(start).toHaveBeenCalledWith("t1", "/deploy", []));
    mentions.mockRestore();
    commands.mockRestore();
    start.mockRestore();
  });

  it("x-chat-slash-none: draws no no-match line for a bare / or while a command still matches", async () => {
    const commands = vi.spyOn(api, "commands").mockResolvedValue([{ name: "review", description: "Review the diff", source: "engine" } as SlashCommand]);
    vi.spyOn(api, "mentions").mockResolvedValue({ skills: [], files: [], threads: [] });
    setup();
    await userEvent.type(box(), "/");
    await screen.findByRole("option", { name: /review/ });
    expect(screen.queryByText(/No command called/)).toBeNull();
    await userEvent.type(box(), "re");
    await screen.findByRole("option", { name: /review/ });
    expect(screen.queryByText(/No command called/)).toBeNull();
    commands.mockRestore();
  });

  it("x-chat-mention: lists the matching files, then the project's threads, six rows at most, with the typed match marked and Thread on a thread row", async () => {
    const files = ["auth/redirect.ts", "auth/redirect.test.ts", "web/redirect.tsx", "docs/redirect-1.md", "docs/redirect-2.md", "docs/redirect-3.md", "docs/redirect-4.md"];
    const mentions = vi.spyOn(api, "mentions").mockResolvedValue({ skills: [], files, threads: [{ id: "t9", title: "Redirect loop on logout" }] });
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
    mentions.mockRestore();
  });

  it("x-chat-slash: typing filters the commands with their descriptions, the first result is ready for Enter and picking sends nothing", async () => {
    const commands = vi.spyOn(api, "commands").mockResolvedValue([
      { name: "review", description: "Review the changes", source: "engine" },
      { name: "resume", description: "Pick up an earlier thread", source: "engine" },
      { name: "rename", description: "Rename this thread", source: "engine" },
      { name: "init", description: "Set up the project", source: "engine" },
    ] as SlashCommand[]);
    const mentions = vi.spyOn(api, "mentions").mockResolvedValue({ skills: [], files: [], threads: [] });
    const start = vi.spyOn(api, "startRun").mockResolvedValue(run);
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
    expect(start).not.toHaveBeenCalled();
    commands.mockRestore();
    mentions.mockRestore();
    start.mockRestore();
  });

  it("x-chat-mention-thread-chip: Copy puts the chip on the clipboard with a Chip copied toast, and remove drops it and leaves the text", async () => {
    vi.stubGlobal("ClipboardItem", undefined);
    const writeText = vi.fn(async (_text: string) => undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    useUi.setState({ toasts: [] });
    const mentions = vi.spyOn(api, "mentions").mockResolvedValue({ skills: [], files: [], threads: [{ id: "t9", title: "Redirect loop on logout" }] });
    setup();
    await userEvent.type(box(), "Also check @redir");
    await screen.findByRole("option", { name: /Redirect loop on logout/ });
    await userEvent.keyboard("{Enter}");
    expect(box()).toHaveValue("Also check ");
    expect(screen.getByTitle("Redirect loop on logout")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Copy thread chip" }));
    await waitFor(() => expect(useUi.getState().toasts.map((toast) => toast.text)).toContain("Chip copied"));
    expect(writeText).toHaveBeenCalledTimes(1);
    expect(writeText.mock.calls[0]?.[0]).toContain("Redirect loop on logout");
    await userEvent.click(screen.getByRole("button", { name: "Remove thread chip" }));
    expect(useComposerChips.getState().chips.t1).toHaveLength(0);
    expect(box()).toHaveValue("Also check ");
    Object.defineProperty(navigator, "clipboard", { value: undefined, configurable: true });
    vi.unstubAllGlobals();
    mentions.mockRestore();
  });

  it("x-chat-streaming, x-phone-stream: a running turn shows Stop in place of Send, and Stop cancels that run", async () => {
    const cancel = vi.spyOn(api, "cancelRun").mockResolvedValue(undefined as never);
    const refreshAll = vi.spyOn(useWorkspace.getState(), "refreshAll").mockResolvedValue(undefined);
    setup({ active_run: { ...run, state: "running" } as Run });
    expect(screen.queryByRole("button", { name: "Send" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Stop" }));
    await waitFor(() => expect(cancel).toHaveBeenCalledExactlyOnceWith("r1"));
    cancel.mockRestore();
    refreshAll.mockRestore();
  });

  it("x-side-streaming: a running side chat reply shows Stop, and Stop cancels the side chat's own run", async () => {
    const cancel = vi.spyOn(api, "cancelRun").mockResolvedValue(undefined as never);
    const refreshAll = vi.spyOn(useWorkspace.getState(), "refreshAll").mockResolvedValue(undefined);
    const sideThread: Thread = { ...thread, id: "side1", active_run: { id: "side-run", state: "running" } as Run };
    vi.spyOn(api, "thread").mockResolvedValue(sideThread);
    if (!vi.isMockFunction(api.queue)) vi.spyOn(api, "queue").mockResolvedValue([]);
    render(<Composer thread={sideThread} engine={null} showContext={false} side />);
    expect(screen.queryByRole("button", { name: "Send" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Stop" }));
    await waitFor(() => expect(cancel).toHaveBeenCalledExactlyOnceWith("side-run"));
    cancel.mockRestore();
    refreshAll.mockRestore();
  });

  it("x-chat-compacting: while the thread compacts the composer waits and says so", async () => {
    const prompt: ThreadItem = { kind: "message", key: "u1", seq: 1, runId: "r1", ts: "", role: "user", text: "/compact", done: true };
    useThreadLogs.setState({ logs: { t1: { ...emptyLog, items: [prompt] } } });
    try {
      setup({ active_run: { ...run, state: "running" } as Run });
      expect(screen.getByPlaceholderText("Waiting for compact to finish")).toBeInTheDocument();
    } finally {
      useThreadLogs.setState({ logs: {}, streams: {}, prompts: {} });
    }
  });

  it("x-chat-mention-thread-chip: picks a thread from @ as a labelled chip and sends its block with the draft", async () => {
    const mentions = vi.spyOn(api, "mentions").mockResolvedValue({
      skills: [], files: [], threads: [{ id: "t9", title: "Calendar feed token" }],
    });
    const start = vi.spyOn(api, "startRun").mockResolvedValue(run);
    setup();
    await userEvent.type(box(), "also check @cal");
    await screen.findByRole("option", { name: /Calendar feed token/ });
    await userEvent.keyboard("{Enter}");
    expect(box()).toHaveValue("also check ");
    expect(useComposerChips.getState().chips.t1?.[0]).toMatchObject({
      kind: "thread", threadId: "t9", title: "Calendar feed token",
    });
    expect(screen.getByTitle("Calendar feed token")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Copy thread chip" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Remove thread chip" })).toBeInTheDocument();
    await userEvent.keyboard("{Enter}");
    await waitFor(() =>
      expect(start).toHaveBeenCalledWith(
        "t1",
        "Thread: [Calendar feed token](orbyn://thread/t9)\n\nalso check",
        [],
      ),
    );
    expect(useComposerChips.getState().chips.t1).toHaveLength(0);
    mentions.mockRestore();
    start.mockRestore();
  });

  it("picks a pull request from # as a labelled chip, removes it, and sends its block with the draft", async () => {
    const pulls = vi.spyOn(pullsApi, "projectPulls").mockResolvedValue([
      { number: 77, title: "Tidy the docs", url: "https://github.com/o/r/pull/77" } as PullRequest,
    ]);
    const start = vi.spyOn(api, "startRun").mockResolvedValue(run);
    setup();
    await userEvent.type(box(), "see #7");
    await screen.findByRole("option", { name: /#77/ });
    await userEvent.keyboard("{Enter}");
    expect(box()).toHaveValue("see ");
    expect(useComposerChips.getState().chips.t1?.[0]).toMatchObject({
      kind: "pull", number: 77, title: "Tidy the docs", url: "https://github.com/o/r/pull/77",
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
    await waitFor(() =>
      expect(start).toHaveBeenCalledWith(
        "t1",
        "Pull request: [#77 Tidy the docs](https://github.com/o/r/pull/77)\n\nsee",
        [],
      ),
    );
    expect(useComposerChips.getState().chips.t1).toHaveLength(0);
    pulls.mockRestore();
    start.mockRestore();
  });

  it.each(["send", "queue", "failure", "steer"])("keeps new attachments during a pending %s", async (mode) => {
    let finish!: (value: never) => void;
    let fail!: (reason: Error) => void;
    const pending = new Promise<never>((resolve, reject) => { finish = resolve; fail = reject; });
    const request = vi.spyOn(api, mode === "queue" ? "enqueue" : mode === "steer" ? "steer" : "startRun").mockReturnValue(pending);
    const upload = vi.spyOn(api, "uploadAttachment")
      .mockResolvedValueOnce({ id: "a1", name: "a.png" } as never)
      .mockResolvedValueOnce({ id: "b1", name: "b.png" } as never);
    useUi.setState({ followUpBehavior: mode === "steer" ? "steer" : "queue" });
    setup(mode === "queue" || mode === "steer" ? { active_run: { ...run, state: "running" } as Run } : {}, mode === "steer" ? steerEngine : null);
    const input = screen.getByLabelText("Attach files", { selector: "input" });
    await userEvent.upload(input, new File(["a"], "a.png"));
    await userEvent.type(box(), "look{Enter}");
    await waitFor(() => expect(request).toHaveBeenCalled());
    if (mode !== "steer") expect(request).toHaveBeenCalledWith("t1", "look", ["a1"]);
    await userEvent.upload(input, new File(["b"], "b.png"));
    await act(async () => {
      if (mode === "failure") fail(new Error("Offline"));
      else finish((mode === "steer" ? { state: "delivered" } : run) as never);
    });
    expect(screen.getByText("b.png")).toBeInTheDocument();
    if (mode === "failure" || mode === "steer") expect(screen.getByText("a.png")).toBeInTheDocument();
    else expect(screen.queryByText("a.png")).not.toBeInTheDocument();
    request.mockRestore();
    upload.mockRestore();
    useUi.setState({ followUpBehavior: "queue" });
  });

  it("sends attachments with the run and reports upload failure", async () => {
    const upload = vi
      .spyOn(api, "uploadAttachment")
      .mockResolvedValueOnce({ id: "a1", name: "a.png" } as never)
      .mockRejectedValueOnce(new ApiFailure("too_large", "Too large.", 413));
    const start = vi.spyOn(api, "startRun").mockResolvedValue(run);
    setup();
    const input = screen.getByLabelText("Attach files", { selector: "input" });
    await userEvent.upload(input, new File(["x"], "a.png"));
    expect(await screen.findByText("a.png")).toBeInTheDocument();
    await userEvent.upload(input, new File(["x"], "b.png"));
    expect(await screen.findByRole("alert")).toHaveTextContent("Too large.");
    await userEvent.type(box(), "look{Enter}");
    expect(start).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Remove b.png" }));
    await userEvent.type(box(), "{Enter}");
    await waitFor(() => expect(start).toHaveBeenCalledWith("t1", "look", ["a1"]));
    upload.mockRestore();
    start.mockRestore();
  });

  it("holds the branch's place in a Git project until the workspace status names it", () => {
    const project = { id: "p", name: "P", path: "/r", trusted: true, is_git: true, managed: false, scratch: false, created_at: "" };
    useWorkspace.setState({
      projects: { data: [project], error: null, loading: false },
      managed: { data: null, error: null, loading: true },
    });
    const { container } = render(<Composer thread={thread} engine={null} showContext />);
    const context = container.querySelector(".composer-context dl");
    expect(context?.children).toHaveLength(2);
    expect(container.querySelector(".composer-branch-pending")).toHaveAttribute("aria-hidden", "true");
    useWorkspace.setState({ managed: { data: null, error: null, loading: false } });
  });

  it("shows engine and model", () => {
    render(<Composer thread={thread} engine={null} showContext />);
    expect(screen.getByText("opus")).toBeInTheDocument();
  });

  it("shows the visible Unmanaged word on the composer chip and in its context row for an engine Orbyn cannot ask", async () => {
    const kiro = {
      id: "kiro", name: "Kiro", installed: true,
      capabilities: { managed: false, permission_modes: ["supervised"], approvals: false, skill_delivery: [] },
    } as unknown as EngineStatus;
    const kiroThread = { ...thread, engine: "kiro", model: "auto" } as Thread;
    const catalog: EngineModels = {
      engine: "kiro", source: "engine", checked_at: "fixture", error: null, fallback: false,
      models: [{ id: "auto", label: "Auto", description: null, is_default: true, custom: false, options: [] }],
      options: [], agents: [], output_styles: [],
    };
    useWorkspace.setState({
      approvals: { data: [], error: null, loading: false },
      engines: { data: [kiro], error: null, loading: false },
    });
    useModelStore.setState({ byEngine: { kiro: catalog }, loading: {}, errors: {} });
    vi.spyOn(api, "thread").mockResolvedValue(kiroThread);
    vi.spyOn(api, "queue").mockResolvedValue([]);
    vi.spyOn(api, "models").mockResolvedValue(catalog);
    render(<Composer thread={kiroThread} engine={kiro} showContext />);
    const chip = await screen.findByRole("button", { name: "Auto" });
    expect(within(chip).getByText("Unmanaged")).toBeVisible();
    expect(screen.getAllByText("Unmanaged").length).toBeGreaterThanOrEqual(2);
    expect(screen.getByText("Orbyn cannot ask before Kiro acts.")).toBeVisible();
    expect(screen.queryByRole("button", { name: /^Permissions:/ })).toBeNull();
  });
});

describe("Composer while the Orbyn service is away", () => {
  afterEach(() => useConnection.setState({ serviceDown: false, restarting: false }));

  it("conn-service-down: keeps the draft, says sending waits for the Orbyn service, and Send is unavailable", () => {
    useConnection.setState({ serviceDown: true });
    useUi.setState({ drafts: { t1: "Fix the redirect" } });
    setup();
    expect(box()).toHaveValue("Fix the redirect");
    expect(box()).toHaveAttribute("placeholder", "Draft saved. Waiting for Orbyn.");
    expect(screen.getByRole("button", { name: "Send, unavailable" })).toBeDisabled();
  });

  it("conn-service-restart: a restarting service keeps the draft and Send stays unavailable", () => {
    useConnection.setState({ serviceDown: true, restarting: true });
    useUi.setState({ drafts: { t1: "Fix the redirect" } });
    setup();
    expect(box()).toHaveValue("Fix the redirect");
    expect(box()).toHaveAttribute("placeholder", "Draft saved. Waiting for Orbyn.");
    expect(screen.getByRole("button", { name: "Send, unavailable" })).toBeDisabled();
  });

  it("reads the queue once on mount and reloads only when the active run changes", async () => {
    const queue = vi.spyOn(api, "queue").mockResolvedValue([]);
    const commands = vi.spyOn(api, "commands").mockResolvedValue([]);
    const view = setup();
    await waitFor(() => expect(queue).toHaveBeenCalledTimes(1));
    expect(commands).not.toHaveBeenCalled();

    view.rerender(<Composer thread={{ ...thread, active_run: run }} engine={null} showContext />);
    await waitFor(() => expect(queue).toHaveBeenCalledTimes(2));
  });
});
