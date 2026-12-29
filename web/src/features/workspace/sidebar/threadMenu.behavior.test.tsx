import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import type { SnoozePreset } from "../../../generated/SnoozePreset";
import type { Run } from "../../../generated/Run";
import type { Thread } from "../../../api/types";
import type { ThreadLifecycle } from "../../../generated/ThreadLifecycle";
import { useDraftStore } from "../../../product/state/draftStore";
import { useCommand } from "../../../product/shell/shortcuts";
import { installMockFetch } from "../../../test-support";
import { useWorkspace } from "../../../product/state/workspace";
import { api } from "../api";
import { archiveThreads, settleThreads, snoozeThreads, wakeThreads } from "./threadActions";
import { undoLatest, useUndoNotice } from "./threadUndo";
import { bulkMenuItems, CustomSnoozeDialog, RenameThreadDialog, snoozeChildren, threadMenuItems, type ThreadMenuInput } from "./threadMenu";

const retired = {
  pinned_at: null,
  archived_at: null,
  settled_at: null,
  snoozed_until: null,
  unread: false,
  auto_settle: null,
  position: 0,
  parent_thread_id: null,
  relation: null,
  permission_mode: "supervised" as const,
};

const thread = (id = "t-1", patch: Partial<Thread> = {}, life: Partial<ThreadLifecycle> = {}): Thread => ({
  id,
  project_id: "p-app",
  title: `Thread ${id}`,
  engine: "claude",
  model: null,
  cwd: `/tmp/${id}`,
  worktree: null,
  skill_profile: null,
  active_run: null,
  last_run_state: "completed",
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
  scratch: false,
  lifecycle: { ...retired, ...life },
  ...patch,
});

const activeRun = (id = "r-1"): Run => ({
  id,
  thread_id: "t-1",
  state: "running",
  error: null,
  started_at: "2026-01-01T00:00:00Z",
  ended_at: null,
});

const noop = () => undefined;

const menu = (overrides: Partial<ThreadMenuInput> = {}, asThread = thread()) => {
  const onRename = vi.fn();
  const onCustomSnooze = vi.fn();
  const onDelete = vi.fn();
  const onFilter = vi.fn();
  const input: ThreadMenuInput = {
    thread: asThread,
    branch: "main",
    projectName: "orbyn-engineering-app",
    filterActive: false,
    presets: [],
    onRename,
    onCustomSnooze,
    onDelete,
    onFilter,
    ...overrides,
  };
  return { items: threadMenuItems(input), onRename, onCustomSnooze, onDelete, onFilter };
};

const item = (items: ReturnType<typeof threadMenuItems>, label: string) => items.find((entry) => entry.label === label);
const children = (items: ReturnType<typeof threadMenuItems>, label: string) =>
  items.find((entry) => entry.label === label)?.children ?? [];

let mock: MockApi;

const sent = () =>
  vi.mocked(fetch).mock.calls.map(([input, init]) => ({
    method: init?.method ?? "GET",
    url: String(input),
    body: typeof init?.body === "string" ? JSON.parse(init.body) as Record<string, unknown> : undefined,
  }));
const patches = () => sent().filter((request) => request.method === "PATCH");
const seed = (...threads: Thread[]) => mock.threads.push(...threads);

beforeEach(() => {
  mock = installMockFetch();
  useDraftStore.setState({ reuseWorktree: null });
  Object.defineProperty(navigator, "clipboard", {
    configurable: true,
    value: { writeText: vi.fn(async () => undefined) },
  });
});

describe("the thread menu", () => {
  it("starts a new thread on the row's branch, and on the row's worktree when it has one", () => {
    const { items: onBranch } = menu();
    item(onBranch, "New chat on main")?.onSelect?.();
    expect(window.location.hash).toBe("#/new/p-app");

    window.location.hash = "";
    const worktree = { path: "/tmp/project-wt/approval-timeout", branch: "approval-timeout", base: "main" };
    const { items: inWorktree } = menu({}, thread("t-1", { worktree }));
    expect(item(inWorktree, "New chat on main")).toBeUndefined();
    item(inWorktree, "New chat in this worktree")?.onSelect?.();
    expect(useDraftStore.getState().reuseWorktree).toBe("approval-timeout");
    expect(window.location.hash).toBe("#/new/p-app");
  });

  it("offers the inverse of a thread's pin, settle and snooze state", () => {
    const { items: fresh } = menu();
    expect(item(fresh, "Pin chat")).toBeDefined();
    expect(item(fresh, "Settle chat")).toBeDefined();
    expect(item(fresh, "Snooze")).toBeDefined();
    expect(item(fresh, "Wake chat")).toBeUndefined();

    const pinned = thread("t-1", {}, { pinned_at: "2026-01-01T00:00:00Z" });
    const settled = thread("t-1", {}, { settled_at: "2026-01-01T00:00:00Z" });
    const snoozed = thread("t-1", {}, { snoozed_until: "2026-01-02T00:00:00Z" });
    expect(item(menu({}, pinned).items, "Unpin chat")).toBeDefined();
    expect(item(menu({}, settled).items, "Un-settle chat")).toBeDefined();
    expect(item(menu({}, snoozed).items, "Wake chat")).toBeDefined();
  });

  it("pins and settles a fresh thread, and offers the custom snooze dialog", async () => {
    const fresh = thread("t-fresh");
    seed(fresh);
    const { items, onCustomSnooze } = menu({}, fresh);
    item(items, "Pin chat")?.onSelect?.();
    item(items, "Settle chat")?.onSelect?.();
    item(items, "Snooze")?.children?.at(-1)?.onSelect?.();
    expect(onCustomSnooze).toHaveBeenCalledWith([expect.objectContaining({ id: "t-fresh" })]);
    await waitFor(() => expect(patches().map((request) => request.body)).toEqual(expect.arrayContaining([
      { pinned: true },
      { settled: true },
    ])));
  });

  it("sends pin, settle, wake and unread changes to the service", async () => {
    const target = thread("t-1", {}, { pinned_at: "2026-01-01T00:00:00Z", settled_at: "2026-01-01T00:00:00Z", snoozed_until: "2026-01-02T00:00:00Z" });
    seed(target);
    const { items } = menu({}, target);
    item(items, "Unpin chat")?.onSelect?.();
    item(items, "Un-settle chat")?.onSelect?.();
    item(items, "Wake chat")?.onSelect?.();
    item(items, "Mark unread")?.onSelect?.();
    await waitFor(() => expect(patches()).toHaveLength(4));
    expect(patches().map((request) => request.body)).toEqual([
      { pinned: false },
      { settled: false },
      { wake: true },
      { unread: true },
    ]);
  });

  it("clears an unread flag without changing the other selected threads", async () => {
    const unread = thread("flagged", {}, { unread: true });
    const read = thread("read");
    seed(unread, read);
    const { items } = menu({}, unread);
    expect(item(items, "Mark unread")).toBeUndefined();
    item(items, "Mark read")?.onSelect?.();
    await waitFor(() => expect(patches()).toHaveLength(1));
    const bulk = bulkMenuItems([unread, read], [], noop, noop);
    item(bulk, "Mark read (1)")?.onSelect?.();
    item(bulk, "Mark unread (1)")?.onSelect?.();
    await waitFor(() => expect(patches().map(({ url, body }) => [url, body])).toEqual([
      ["/api/threads/flagged", { unread: false }],
      ["/api/threads/flagged", { unread: false }],
      ["/api/threads/read", { unread: true }],
    ]));
  });

  it("opens the thread's find bar from the row menu", () => {
    menu().items.find((entry) => entry.label === "Find in chat")?.onSelect?.();
    expect(window.location.hash).toBe("#/threads/t-1");
  });

  it("Find in thread waits for a thread screen that registers chat.find after the click (a lazy route chunk)", async () => {
    const run = vi.fn();
    vi.useFakeTimers();
    try {
      menu().items.find((entry) => entry.label === "Find in chat")?.onSelect?.();
      await act(async () => { await vi.advanceTimersByTimeAsync(0); });
      expect(run).not.toHaveBeenCalled();
      function LateThread() { useCommand("chat.find", run); return null; }
      render(<LateThread />);
      expect(run).toHaveBeenCalledTimes(1);
    } finally {
      vi.useRealTimers();
    }
  });

  it("renames the thread and asks the service to regenerate its title", async () => {
    const { items, onRename } = menu();
    item(items, "Rename chat")?.onSelect?.();
    expect(onRename).toHaveBeenCalledTimes(1);

    seed(thread());
    item(items, "Regenerate title")?.onSelect?.();
    await waitFor(() => expect(sent().some((request) => request.url === "/api/threads/t-1/title")).toBe(true));
  });

  it("turns a scratch thread into a project, and keeps that action off while the thread runs", async () => {
    const scratch = thread("t-1", { scratch: true });
    const { items } = menu({}, scratch);
    const turn = item(items, "Turn into project");
    expect(turn?.disabled).not.toBe(true);
    expect(item(items, "Filter by orbyn-engineering-app")).toBeUndefined();
    expect(item(items, "Project settings")).toBeUndefined();
    turn?.onSelect?.();
    await waitFor(() => expect(sent().some((request) => request.method === "POST" && request.url === "/api/threads/t-1/adopt")).toBe(true));

    expect(item(menu({}, thread("t-run", { scratch: true, active_run: activeRun() })).items, "Turn into project")?.disabled).toBe(true);
  });

  it("filters the sidebar by project, or clears the filter, from the row menu", () => {
    const filtered = menu({ filterActive: true });
    expect(item(filtered.items, "Show all projects")).toBeDefined();
    item(filtered.items, "Show all projects")?.onSelect?.();
    expect(filtered.onFilter).toHaveBeenCalledTimes(1);

    const byProject = menu({ filterActive: false, projectName: "orbyn-engineering-app" });
    expect(item(byProject.items, "Filter by orbyn-engineering-app")).toBeDefined();
    item(byProject.items, "Filter by orbyn-engineering-app")?.onSelect?.();
    expect(byProject.onFilter).toHaveBeenCalledTimes(1);
  });

  it("shows the thread's own auto-settle choice and writes the choice the person picks", async () => {
    seed(thread("t-1", {}, { auto_settle: false }));
    const { items } = menu({}, thread("t-1", {}, { auto_settle: false }));
    const choices = children(items, "Auto-settle behavior");
    expect(choices.find((choice) => choice.label === "Enabled")?.selected).toBe(false);
    expect(choices.find((choice) => choice.label === "Disabled")?.selected).toBe(true);
    choices.find((choice) => choice.label === "Enabled")?.onSelect?.();
    choices.find((choice) => choice.label === "Disabled")?.onSelect?.();
    await waitFor(() => expect(patches().map((request) => request.body)).toEqual(expect.arrayContaining([
      { auto_settle: "enabled" },
      { auto_settle: "disabled" },
    ])));
  });

  it("copies the thread's path, branch, id and reference", async () => {
    seed(thread("t-1"));
    const withBranch = menu();
    const copy = withBranch.items.find((entry) => entry.label === "Copy");
    expect(copy?.children?.map((entry) => entry.label)).toEqual(["Reference", "Path", "Branch", "Chat ID"]);
    item(withBranch.items, "Copy");
    copy?.children?.find((entry) => entry.label === "Path")?.onSelect?.();
    copy?.children?.find((entry) => entry.label === "Branch")?.onSelect?.();
    copy?.children?.find((entry) => entry.label === "Chat ID")?.onSelect?.();
    await waitFor(() => expect(vi.mocked(navigator.clipboard.writeText).mock.calls).toHaveLength(3));
    expect(vi.mocked(navigator.clipboard.writeText).mock.calls.map(([text]) => text)).toEqual([
      "/tmp/t-1",
      "main",
      "t-1",
    ]);

    copy?.children?.find((entry) => entry.label === "Reference")?.onSelect?.();
    await waitFor(() =>
      expect(vi.mocked(navigator.clipboard.writeText).mock.calls.map(([text]) => text)).toContain("https://example.com/pull/42"),
    );

    const withoutBranch = menu({ branch: null });
    expect(children(withoutBranch.items, "Copy").map((entry) => entry.label)).toEqual(["Reference", "Path", "Chat ID"]);
  });

  it("keeps archive and delete off while the thread runs, and asks the right callback otherwise", async () => {
    const running = menu({}, thread("t-1", { active_run: activeRun() }));
    expect(item(running.items, "Archive chat")?.disabled).toBe(true);
    expect(item(running.items, "Delete")?.disabled).toBe(true);

    seed(thread("t-1"));
    const ready = menu();
    item(ready.items, "Archive chat")?.onSelect?.();
    item(ready.items, "Delete")?.onSelect?.();
    await waitFor(() => expect(patches()).toEqual([expect.objectContaining({ body: { archived: true } })]));
    expect(ready.onDelete).toHaveBeenCalledWith([expect.objectContaining({ id: "t-1" })]);
  });

  it("offers project settings on a project thread", () => {
    seed(thread());
    const { items } = menu();
    item(items, "Project settings")?.onSelect?.();
    expect(window.location.hash).toBe("#/settings/projects");
  });
});

describe("the bulk thread menu", () => {
  const presets: SnoozePreset[] = [{ label: "Later today", minutes: 120 }];

  it("counts pins, settles, snoozes and deletes over the whole selection", () => {
    const pinned = thread("a", {}, { pinned_at: "2026-01-01T00:00:00Z" });
    const settled = thread("b", {}, { settled_at: "2026-01-01T00:00:00Z", pinned_at: "2026-01-01T00:00:00Z" });
    const running = thread("c", { active_run: activeRun() });
    const items = bulkMenuItems([pinned, settled, running], presets, noop, noop);
    expect(items.map((entry) => entry.label)).toEqual([
      "Unpin (2)",
      "Settle (3)",
      "Snooze (3)",
      "Regenerate titles (3)",
      "Mark unread (3)",
      "Delete (3)",
    ]);
    expect(item(items, "Settle (3)")?.disabled).not.toBe(true);
    expect(item(items, "Delete (3)")?.disabled).toBe(true);
    expect(children(items, "Snooze (3)")[0]?.label).toMatch(/^Later today \(/);
  });

  it("has a Settle action that is off when every selected thread is already settled", () => {
    const items = bulkMenuItems([thread("a", {}, { settled_at: "2026-01-01T00:00:00Z" })], [], noop, noop);
    expect(item(items, "Settle (1)")?.disabled).toBe(true);
    expect(item(items, "Unpin (1)")).toBeUndefined();
  });

  it("unpins, settles and marks only the rows each action applies to", async () => {
    const pinned = thread("a", {}, { pinned_at: "2026-01-01T00:00:00Z" });
    const active = thread("b");
    const settled = thread("c", {}, { settled_at: "2026-01-01T00:00:00Z" });
    seed(pinned, active, settled);
    const items = bulkMenuItems([pinned, active, settled], [], noop, noop);
    item(items, "Unpin (1)")?.onSelect?.();
    item(items, "Settle (3)")?.onSelect?.();
    item(items, "Mark unread (3)")?.onSelect?.();
    await waitFor(() => expect(patches()).toHaveLength(6));
    expect(patches().map((request) => [request.url, request.body])).toEqual(expect.arrayContaining([
      ["/api/threads/a", { pinned: false }],
      ["/api/threads/b", { settled: true }],
      ["/api/threads/a", { settled: true }],
      ["/api/threads/a", { unread: true }],
      ["/api/threads/b", { unread: true }],
      ["/api/threads/c", { unread: true }],
    ]));
  });

  it("regenerates every selected title and hands deletion to the sidebar", async () => {
    const a = thread("a");
    const b = thread("b");
    seed(a, b);
    const onDelete = vi.fn();
    const items = bulkMenuItems([a, b], [], noop, onDelete);
    item(items, "Regenerate titles (2)")?.onSelect?.();
    item(items, "Delete (2)")?.onSelect?.();
    await waitFor(() => expect(sent().filter((request) => request.url.endsWith("/title"))).toHaveLength(2));
    expect(onDelete).toHaveBeenCalledWith([a, b]);
  });

  it("opens the custom snooze choice and snoozes through a preset", async () => {
    const a = thread("a");
    seed(a);
    const onCustom = vi.fn();
    const items = bulkMenuItems([a], presets, onCustom, noop);
    const snooze = children(items, "Snooze (1)");
    expect(snooze.at(-1)?.label).toBe("Custom…");
    snooze.at(-1)?.onSelect?.();
    expect(onCustom).toHaveBeenCalledWith([a]);
    snooze[0]?.onSelect?.();
    await waitFor(() => expect(patches()).toHaveLength(1));
    expect(typeof patches()[0]?.body?.snoozed_until).toBe("string");
    expect(new Date(String(patches()[0]?.body?.snoozed_until)).getTime()).toBeGreaterThan(Date.now());
  });
});

describe("snoozeChildren", () => {
  it("names when each preset wakes the thread and offers a custom time", () => {
    const items = snoozeChildren([thread()], [{ label: "Tomorrow", minutes: 60 }], noop);
    expect(items[0]?.label).toMatch(/^Tomorrow \(/);
    expect(items[1]).toMatchObject({ label: "Custom…", separatorBefore: true });
  });

  it("has no custom row when the caller has no custom dialog", () => {
    expect(snoozeChildren([thread()], [{ label: "Tomorrow", minutes: 60 }])).toHaveLength(1);
  });
});

describe("RenameThreadDialog", () => {
  it("opens on the title, selected, and saves a new title", async () => {
    const user = userEvent.setup();
    seed(thread("t-1", { title: "Old title" }));
    const onClose = vi.fn();
    render(<RenameThreadDialog thread={thread("t-1", { title: "Old title" })} onClose={onClose} />);
    const field = screen.getByRole("textbox", { name: "Chat title" });
    expect(field).toHaveValue("Old title");
    expect(field).toHaveFocus();
    await user.clear(field);
    expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
    // Enter on an empty title keeps the dialog open and writes nothing.
    fireEvent.submit(field.closest("form")!);
    expect(onClose).not.toHaveBeenCalled();
    expect(patches()).toEqual([]);
    await user.type(field, "New title");
    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(patches()).toEqual([expect.objectContaining({ body: { title: "New title" } })]));
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("saves with Enter, and closes without a write when the title did not change", async () => {
    const user = userEvent.setup();
    seed(thread("t-1", { title: "Same" }));
    const onClose = vi.fn();
    render(<RenameThreadDialog thread={thread("t-1", { title: "Same" })} onClose={onClose} />);
    const field = screen.getByRole("textbox", { name: "Chat title" });
    await user.clear(field);
    await user.type(field, "Renamed");
    fireEvent.submit(field.closest("form")!);
    await waitFor(() => expect(patches()).toEqual([expect.objectContaining({ body: { title: "Renamed" } })]));

    render(<RenameThreadDialog thread={thread("t-2", { title: "Same" })} onClose={onClose} />);
    await user.click(screen.getAllByRole("button", { name: "Save" }).at(-1)!);
    expect(onClose).toHaveBeenCalledTimes(2);
    expect(patches()).toHaveLength(1);
  });

  it("closes on Cancel and on the dialog's Escape", async () => {
    const user = userEvent.setup();
    const onClose = vi.fn();
    render(<RenameThreadDialog thread={thread("t-1")} onClose={onClose} />);
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(onClose).toHaveBeenCalledTimes(1);

    render(<RenameThreadDialog thread={thread("t-2")} onClose={onClose} />);
    const dialog = screen.getAllByRole("dialog", { name: "Rename chat" }).at(-1)!;
    fireEvent(dialog, new Event("cancel", { cancelable: true }));
    expect(onClose).toHaveBeenCalledTimes(2);
  });
});

describe("CustomSnoozeDialog", () => {
  it("starts on a date and time an hour out, then switches to a duration in hours", async () => {
    const user = userEvent.setup();
    render(<CustomSnoozeDialog threads={[thread()]} onClose={noop} />);
    const date = screen.getByRole("tab", { name: "Date and time" });
    expect(date).toHaveAttribute("aria-selected", "true");
    const wake = screen.getByLabelText("Wake at");
    expect((wake as HTMLInputElement).value).not.toBe("");
    expect(screen.getByRole("button", { name: "Snooze" })).toBeEnabled();

    await user.click(screen.getByRole("tab", { name: "Duration" }));
    expect(screen.getByRole("tab", { name: "Duration" })).toHaveAttribute("aria-selected", "true");
    expect(screen.queryByLabelText("Wake at")).toBeNull();
    expect(screen.getByLabelText("Hours")).toHaveValue(1);
    expect(screen.getByRole("button", { name: "Snooze" })).toBeEnabled();
  });

  it("will not snooze into the past or for zero hours", () => {
    const { unmount } = render(<CustomSnoozeDialog threads={[thread()]} onClose={noop} />);
    fireEvent.change(screen.getByLabelText("Wake at"), { target: { value: "2020-01-01T00:00" } });
    expect(screen.getByRole("button", { name: "Snooze" })).toBeDisabled();
    unmount();

    render(<CustomSnoozeDialog threads={[thread()]} onClose={noop} />);
    fireEvent.click(screen.getByRole("tab", { name: "Duration" }));
    fireEvent.change(screen.getByLabelText("Hours"), { target: { value: "0" } });
    expect(screen.getByRole("button", { name: "Snooze" })).toBeDisabled();
    fireEvent.change(screen.getByLabelText("Hours"), { target: { value: "2" } });
    expect(screen.getByRole("button", { name: "Snooze" })).toBeEnabled();
  });

  it("snoozes for the chosen duration, tells the service, and closes", async () => {
    const user = userEvent.setup();
    seed(thread("t-1"));
    const onClose = vi.fn();
    render(<CustomSnoozeDialog threads={[thread("t-1")]} onClose={onClose} />);
    await user.click(screen.getByRole("tab", { name: "Duration" }));
    fireEvent.change(screen.getByLabelText("Hours"), { target: { value: "2" } });
    const before = Date.now();
    await user.click(screen.getByRole("button", { name: "Snooze" }));
    await waitFor(() => expect(patches()).toHaveLength(1));
    const until = new Date(String(patches()[0]?.body?.snoozed_until)).getTime();
    expect(until).toBeGreaterThanOrEqual(before + 2 * 3_600_000 - 1_000);
    expect(until).toBeLessThanOrEqual(Date.now() + 2 * 3_600_000 + 1_000);
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("closes on Cancel", async () => {
    const user = userEvent.setup();
    const onClose = vi.fn();
    render(<CustomSnoozeDialog threads={[thread()]} onClose={onClose} />);
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});

describe("undoing shelf changes", () => {
  it("restores only the original pins in an archived batch", async () => {
    const pinned = thread("pin", {}, { pinned_at: "2026-01-01T00:00:00Z" });
    const plain = thread("plain");
    seed(pinned, plain);
    await archiveThreads([pinned, plain]);
    await undoLatest();
    expect(patches().slice(2).map(({ url, body }) => [url, body])).toEqual([
      ["/api/threads/pin", { archived: false, pinned: true }],
      ["/api/threads/plain", { archived: false }],
    ]);
  });

  it("keeps the earliest saved deadline when a chat is snoozed twice before undo", async () => {
    const original = "2099-01-01T00:00:00Z";
    const first = thread("repeat", {}, { snoozed_until: original });
    const later = new Date("2099-02-01T00:00:00Z");
    seed(first);
    await snoozeThreads([first], later);
    await snoozeThreads([thread("repeat", {}, { snoozed_until: later.toISOString() })], new Date("2099-03-01T00:00:00Z"));
    await undoLatest();
    expect(patches().slice(2).map(({ body }) => body)).toEqual([{ snoozed_until: original }]);
  });

  it("does not re-snooze a thread that woke before Undo", async () => {
    const target = thread("awake", {}, { snoozed_until: "2099-01-01T00:00:00Z" });
    seed(target);
    await snoozeThreads([target], new Date("2099-02-01T00:00:00Z"));
    await wakeThreads([target]);
    await undoLatest();
    expect(patches()).toHaveLength(2);
    expect(useWorkspace.getState().threads[target.id]?.lifecycle?.snoozed_until).toBeNull();
  });

  it("waits for the last response and only undoes successful changes", async () => {
    const first = thread("early");
    const slow = thread("slow");
    const until = new Date("2099-01-01T00:00:00Z");
    let fail!: (error: Error) => void;
    const delayed = new Promise<Thread>((_, reject) => { fail = reject; });
    const spy = vi.spyOn(api, "patchThread")
      .mockResolvedValueOnce(thread(first.id, {}, { snoozed_until: until.toISOString() }))
      .mockReturnValueOnce(delayed);
    try {
      const batch = snoozeThreads([first, slow], until);
      await waitFor(() => expect(useWorkspace.getState().threads[first.id]).toBeDefined());
      expect(useUndoNotice.getState().notice).toBeNull();
      fail(new Error("Write failed"));
      expect(await batch).toBe(false);
      expect(useUndoNotice.getState().notice).toEqual({ action: "Snoozed", count: 1 });
      spy.mockResolvedValueOnce(first);
      await undoLatest();
      expect(spy).toHaveBeenCalledTimes(3);
      expect(spy).toHaveBeenLastCalledWith(first.id, { wake: true });
    } finally {
      spy.mockRestore();
    }
  });

  it("omits expired deadlines when undoing settle or snooze", async () => {
    const target = thread("expired", {}, { snoozed_until: "2000-01-01T00:00:00Z" });
    seed(target);
    await settleThreads([target]);
    await undoLatest();
    expect(patches().at(-1)?.body).toEqual({ settled: false });
    await snoozeThreads([target], new Date("2099-01-01T00:00:00Z"));
    await undoLatest();
    expect(patches().at(-1)?.body).toEqual({ wake: true });
  });
});
