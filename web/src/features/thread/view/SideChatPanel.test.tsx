import { act, render, renderHook, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ApiFailure, api } from "../../../api/client";
import type { Thread } from "../../../api/types";
import type { ThreadLifecycle } from "../../../generated/ThreadLifecycle";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Toasts } from "../../../product/ui/Toasts";
import { installMockFetch } from "../../../test-support";
import { wireWrites } from "../../../wire.test-support";
import * as familyApi from "../../family";
import { useThreadSettings } from "../composer/chips/useThreadSettings";
import { MessageActions, ThreadScope } from "../messages/MessageActions";
import { SideChatPanel, SideThreadActions } from "./SideChatPanel";

vi.mock("../Transcript", () => ({
  Transcript: ({ threadId, active }: { threadId: string; active: boolean }) => (
    <div data-testid="transcript">{`${threadId}: ${active ? "live" : "idle"}`}</div>
  ),
}));

vi.mock("../composer/Composer", () => ({
  Composer: ({ thread }: { thread: { id: string } }) => (
    <div data-testid="composer">
      {`Composer for ${thread.id}`}
      <textarea aria-label="Message Side chat" />
    </div>
  ),
}));

const lifecycle = (over: Partial<ThreadLifecycle> = {}): ThreadLifecycle => ({
  pinned_at: null,
  archived_at: null,
  settled_at: null,
  snoozed_until: null,
  unread: false,
  auto_settle: null,
  position: 0,
  parent_thread_id: null,
  relation: null,
  permission_mode: "supervised",
  ...over,
});

const thread = (over: Partial<Thread> = {}): Thread => ({
  id: "t-done",
  project_id: "p",
  title: "Explain how the event log resumes",
  engine: "claude",
  model: null,
  cwd: "/repo",
  worktree: null,
  skill_profile: null,
  active_run: null,
  last_run_state: null,
  scratch: false,
  created_at: "2026-11-01T00:00:00Z",
  updated_at: "2026-11-01T00:00:00Z",
  lifecycle: lifecycle(),
  ...over,
});

const side = (id: string, over: Partial<Thread> = {}) =>
  thread({
    id,
    title: `Side chat: ${id}`,
    created_at: "2026-11-02T00:00:00Z",
    lifecycle: lifecycle({ relation: "side", parent_thread_id: "t-done" }),
    ...over,
  });

const show = (sides: Thread[], selected: string | null, parent = thread()) => {
  useWorkspace.setState({ threads: { [parent.id]: parent, ...Object.fromEntries(sides.map((entry) => [entry.id, entry])) } });
  useUi.setState({ sideChat: selected, toasts: [] });
  return render(<SideChatPanel parent={parent} />);
};

beforeEach(() => {
  installMockFetch();
});

afterEach(() => {
  vi.restoreAllMocks();
});

it("changes a side provider without overwriting the main thread or default model", async () => {
  const parent = thread();
  const chat = side("provider", { lifecycle: lifecycle({ relation: "side_chat", parent_thread_id: parent.id }) });
  useWorkspace.setState({ threads: { [parent.id]: parent, [chat.id]: chat } });
  const previous = useUi.getState().lastModel;
  const next = { engine: "codex", model: "astra" };
  const switchEngine = vi.spyOn(api, "switchEngine").mockResolvedValue({ ...chat, ...next });
  const { result } = renderHook(() => useThreadSettings(chat, vi.fn()));
  await act(async () => result.current.pickModel(next));
  expect(switchEngine).toHaveBeenCalledExactlyOnceWith(chat.id, next.engine, next.model);
  expect(useWorkspace.getState().threads[chat.id]).toMatchObject(next);
  expect(useWorkspace.getState().threads[parent.id]).toEqual(parent);
  expect(useUi.getState().lastModel).toEqual(previous);
});

it("only adds a completed answer to the existing main draft on request", async () => {
  const user = userEvent.setup();
  const parent = thread();
  const chat = side("answer", { lifecycle: lifecycle({ relation: "side_chat", parent_thread_id: parent.id }) });
  useWorkspace.setState({ threads: { [parent.id]: parent, [chat.id]: chat } });
  useUi.setState({ drafts: { [parent.id]: "Keep this", [chat.id]: "Separate draft" } });
  const actions = (done: boolean) => (
    <ThreadScope.Provider value={chat.id}>
      <MessageActions role="assistant" runId="reply" text="A useful answer" done={done} />
    </ThreadScope.Provider>
  );
  const view = render(actions(false));
  expect(screen.queryByRole("button", { name: "Add to main draft" })).toBeNull();
  view.rerender(actions(true));
  expect(screen.queryByRole("button", { name: "Fork from this response" })).toBeNull();
  await user.click(screen.getByRole("button", { name: "Add to main draft" }));
  expect(useUi.getState().drafts).toMatchObject({
    [parent.id]: "Keep this\n\nFrom a side chat:\nA useful answer",
    [chat.id]: "Separate draft",
  });
  expect(wireWrites()).toEqual([]);
});

it("waits for an explicit click to start a side fork", () => {
  show([], null);
  expect(screen.getByText("No side chat open")).toBeVisible();
  expect(screen.getByRole("button", { name: "Start a side chat" })).toBeEnabled();
  expect(wireWrites()).toEqual([]);
});

it("retries a failed start beside a running parent without changing the main draft", async () => {
  const user = userEvent.setup();
  const parent = thread({
    active_run: { id: "r", thread_id: "t-done", state: "running", error: null, started_at: "", ended_at: null },
  });
  const chat = side("new", { title: "Side chat", lifecycle: lifecycle({ relation: "side_chat", parent_thread_id: parent.id }) });
  const fork = vi.spyOn(api, "startSideChat")
    .mockRejectedValueOnce(new ApiFailure("unavailable", "Try again.", 503))
    .mockResolvedValue(chat);
  useUi.setState({ drafts: { [parent.id]: "In progress" } });
  show([], null, parent);
  await user.click(screen.getByRole("button", { name: "Start a side chat" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Try again.");
  await user.click(screen.getByRole("button", { name: "Start a side chat" }));
  expect(await screen.findByTestId("composer")).toHaveTextContent("Composer for new");
  expect(screen.getByRole("button", { name: "Side chat 1" })).toHaveAttribute("aria-pressed", "true");
  expect(fork).toHaveBeenCalledWith(parent.id);
  expect(useUi.getState().drafts[parent.id]).toBe("In progress");
  expect(wireWrites()).toEqual([]);
});

it("shows a chip for every side chat, in order, and switches between them", async () => {
  const user = userEvent.setup();
  const newest = side("side-new", { title: "Named chat" });
  const oldest = side("side-old", { title: "  ", created_at: "2026-11-01T12:00:00Z" });
  show([newest, oldest], newest.id);
  const chats = screen.getByRole("group", { name: "Side chats" });
  const named = within(chats).getByRole("button", { name: "Named chat" });
  const unnamed = within(chats).getByRole("button", { name: "Side chat 1" });
  expect(named).toHaveAttribute("aria-pressed", "true");
  expect(unnamed).toHaveAttribute("aria-pressed", "false");
  await user.click(unnamed);
  expect(unnamed).toHaveAttribute("aria-pressed", "true");
  expect(named).toHaveAttribute("aria-pressed", "false");
  expect(useUi.getState().sideChat).toBe("side-old");
  expect(screen.getByTestId("transcript")).toHaveTextContent("side-old: idle");
});

it("keeps side history read-only and points questions to the parent", () => {
  show([side("side-1")], "side-1");
  expect(screen.getByRole("button", { name: "New side chat" })).toBeEnabled();
  expect(screen.queryByTestId("composer")).toBeNull();
  expect(screen.getByRole("button", { name: "Ask Chief of Staff" })).toBeVisible();
  expect(wireWrites()).toEqual([]);
});

it("does not show a side chat that belongs to another thread", () => {
  const mine = side("side-mine", { title: "My side chat" });
  const foreign = side("side-other", { lifecycle: lifecycle({ relation: "side", parent_thread_id: "other" }) });
  show([mine, foreign], foreign.id);
  expect(screen.getByText("No side chat open")).toBeVisible();
  expect(screen.getByRole("button", { name: "My side chat" })).toHaveAttribute("aria-pressed", "false");
  expect(screen.queryByTestId("composer")).toBeNull();
});

it("panel-side: marks a running side chat live and disables Bring back while the parent runs", () => {
  const parent = thread({
    active_run: { id: "r", thread_id: "t-done", state: "running", error: null, started_at: "", ended_at: null },
  });
  const running = side("side-run", {
    active_run: { id: "sr", thread_id: "side-run", state: "running", error: null, started_at: "", ended_at: null },
  });
  show([running], running.id, parent);
  expect(screen.getByTestId("transcript")).toHaveTextContent("side-run: live");
  const bringBack = screen.getByRole("button", { name: "Bring back" });
  expect(bringBack).toBeDisabled();
  expect(bringBack).toHaveAttribute("title", "Available when the thread is idle");
});

it("brings a used side chat back and says what happens next", async () => {
  const bring = vi.spyOn(api, "bringBack").mockResolvedValue(undefined);
  const user = userEvent.setup();
  const used = side("side-used", { last_run_state: "completed" });
  show([used], used.id);
  render(<Toasts />);
  const bringBack = screen.getByRole("button", { name: "Bring back" });
  expect(bringBack).toBeEnabled();
  await user.click(bringBack);
  expect(await screen.findByText("The thread gets this with your next message")).toBeVisible();
  expect(bring).toHaveBeenCalledExactlyOnceWith("side-used");
  bring.mockRestore();
});

it("says when bringing a side chat back fails", async () => {
  const bring = vi.spyOn(api, "bringBack").mockRejectedValue(new ApiFailure("unavailable", "The service is unavailable.", 503));
  const user = userEvent.setup();
  const used = side("side-used", { last_run_state: "completed" });
  show([used], used.id);
  render(<Toasts />);
  await user.click(screen.getByRole("button", { name: "Bring back" }));
  expect(await screen.findByText("Couldn't bring it back. The service is unavailable.")).toBeVisible();
  bring.mockRestore();
});

it("deletes a side chat after confirming, and leaves the parent thread alone", async () => {
  const user = userEvent.setup();
  const doomed = side("side-delete");
  show([doomed], doomed.id);
  await user.click(screen.getByRole("button", { name: "Delete" }));
  const dialog = await screen.findByRole("dialog", { name: "Delete this side chat?" });
  expect(dialog).toHaveTextContent("Deleting this side chat removes its messages and checkpoints. The main chat and worktree changes stay.");
  await user.click(within(dialog).getByRole("button", { name: "Delete" }));
  expect(await screen.findByText("No side chat open")).toBeVisible();
  expect(useUi.getState().sideChat).toBeNull();
  expect(useWorkspace.getState().threads["side-delete"]).toBeUndefined();
  expect(useWorkspace.getState().threads["t-done"]).toBeDefined();
  expect(wireWrites()).toEqual([{ method: "DELETE", path: "/api/threads/side-delete" }]);
});

it("does not cascade a side deletion into another thread", async () => {
  const user = userEvent.setup();
  const parent = thread();
  const chat = side("branch", { lifecycle: lifecycle({ relation: "side_chat", parent_thread_id: parent.id }) });
  const child = thread({ id: "visible-fork", lifecycle: lifecycle({ relation: "fork", parent_thread_id: chat.id }) });
  vi.spyOn(familyApi, "readFamily").mockResolvedValue({ thread_id: chat.id, root_thread_id: parent.id, threads: [parent, chat, child] });
  show([chat], chat.id);
  await user.click(screen.getByRole("button", { name: "Delete" }));
  const dialog = await screen.findByRole("dialog", { name: "Delete this side chat?" });
  await user.click(within(dialog).getByRole("button", { name: "Delete" }));
  expect(await screen.findByText(/This side chat has linked threads/)).toBeVisible();
  expect(wireWrites()).toEqual([]);
});

it("keeps the side chat when the delete is cancelled", async () => {
  const user = userEvent.setup();
  show([side("side-keep")], "side-keep");
  await user.click(screen.getByRole("button", { name: "Delete" }));
  const dialog = await screen.findByRole("dialog", { name: "Delete this side chat?" });
  await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
  expect(screen.queryByRole("dialog", { name: "Delete this side chat?" })).toBeNull();
  expect(screen.getByTestId("transcript")).toHaveTextContent("side-keep");
  expect(useWorkspace.getState().threads["side-keep"]).toBeDefined();
  expect(wireWrites()).toEqual([]);
});

it("keeps a side chat with no recorded run when closing", async () => {
  const user = userEvent.setup();
  show([side("side-unused")], "side-unused");
  await user.click(screen.getByRole("button", { name: "Close Side chat" }));
  expect(await screen.findByText("No side chat open")).toBeVisible();
  expect(useUi.getState().sideChat).toBeNull();
  expect(useWorkspace.getState().threads["side-unused"]).toBeDefined();
  expect(wireWrites()).toEqual([]);
});

it("closes a used side chat but keeps its thread", async () => {
  const user = userEvent.setup();
  const used = side("side-kept", { last_run_state: "completed" });
  show([used], used.id);
  await user.click(screen.getByRole("button", { name: "Close Side chat" }));
  expect(await screen.findByText("No side chat open")).toBeVisible();
  expect(useUi.getState().sideChat).toBeNull();
  expect(useWorkspace.getState().threads["side-kept"]).toBeDefined();
  expect(wireWrites()).toEqual([]);
});

it("closing a directly opened side thread returns to its parent and keeps both side threads", async () => {
  const parent = thread();
  const opened = side("side-opened");
  const previous = side("side-previous");
  useWorkspace.setState({ threads: { [parent.id]: parent, [opened.id]: opened, [previous.id]: previous } });
  useUi.setState({ sideChat: previous.id });
  window.location.hash = `#/threads/${opened.id}`;
  render(<SideThreadActions side={opened} />);
  await userEvent.click(screen.getByRole("button", { name: "Close Side chat" }));
  expect(window.location.hash).toBe(`#/threads/${parent.id}`);
  expect(useWorkspace.getState().threads[previous.id]).toBeDefined();
  expect(useWorkspace.getState().threads[opened.id]).toBeDefined();
  expect(wireWrites()).toEqual([]);
});

it("UX-538: moves keyboard focus to the side-chat composer after Start a side chat succeeds and recovers on failure", async () => {
  const user = userEvent.setup();
  const parent = thread();
  const chat = side("side-focus", { title: "Side chat", lifecycle: lifecycle({ relation: "side_chat", parent_thread_id: parent.id }) });
  vi.spyOn(api, "startSideChat")
    .mockRejectedValueOnce(new ApiFailure("unavailable", "Try again.", 503))
    .mockResolvedValueOnce(chat)
    .mockRejectedValueOnce(new ApiFailure("unavailable", "Second start failed.", 503));

  show([], null, parent);
  const startBtn = screen.getByRole("button", { name: "Start a side chat" });
  startBtn.focus();
  await user.keyboard("{Enter}");
  expect(await screen.findByRole("alert")).toHaveTextContent("Try again.");
  expect(screen.getByRole("button", { name: "Start a side chat" })).toHaveFocus();

  await user.keyboard("{Enter}");
  const composerInput = await screen.findByRole("textbox", { name: "Message Side chat" });
  expect(composerInput).toHaveFocus();

  // Failing "New side chat" while a side chat is already open returns focus to "New side chat", not the old composer.
  const newBtn = screen.getByRole("button", { name: "New side chat" });
  newBtn.focus();
  await user.keyboard("{Enter}");
  expect(await screen.findByRole("alert")).toHaveTextContent("Second start failed.");
  expect(screen.getByRole("button", { name: "New side chat" })).toHaveFocus();
});

it("UX-538: preserves deliberate user focus outside SideChatPanel while starting a side chat", async () => {
  const user = userEvent.setup();
  const parent = thread();
  const chat = side("side-slow", { title: "Side chat", lifecycle: lifecycle({ relation: "side_chat", parent_thread_id: parent.id }) });
  let resolveStart!: (value: Thread) => void;
  vi.spyOn(api, "startSideChat").mockImplementationOnce(
    () => new Promise<Thread>((resolve) => { resolveStart = resolve; }),
  );

  useWorkspace.setState({ threads: { [parent.id]: parent } });
  useUi.setState({ sideChat: null, toasts: [] });
  render(
    <>
      <button type="button">Main composer</button>
      <SideChatPanel parent={parent} />
    </>,
  );

  const startBtn = screen.getByRole("button", { name: "Start a side chat" });
  startBtn.focus();
  await user.keyboard("{Enter}");

  const outside = screen.getByRole("button", { name: "Main composer" });
  await user.click(outside);
  expect(outside).toHaveFocus();

  await act(async () => {
    resolveStart(chat);
  });
  expect(await screen.findByRole("textbox", { name: "Message Side chat" })).toBeVisible();
  expect(outside).toHaveFocus();
});
