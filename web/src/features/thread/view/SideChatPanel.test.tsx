import { render, screen, waitFor, within } from "@testing-library/react";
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
import { SideChatPanel, SideThreadActions } from "./SideChatPanel";

vi.mock("../Transcript", () => ({
  Transcript: ({ threadId, active }: { threadId: string; active: boolean }) => (
    <div data-testid="transcript">{`${threadId}: ${active ? "live" : "idle"}`}</div>
  ),
}));

vi.mock("../composer/Composer", () => ({
  Composer: ({ thread }: { thread: { id: string } }) => <div data-testid="composer">{`Composer for ${thread.id}`}</div>,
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

it("x-side-empty: starts a side chat from the empty panel and shows it", async () => {
  const user = userEvent.setup();
  show([], null);
  expect(screen.getByText("No side chat open")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Start a side chat" }));
  expect(await screen.findByTestId("transcript")).toHaveTextContent(": idle");
  expect(screen.getByRole("button", { name: "Close Side chat" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Bring back" })).toBeDisabled();
  const created = Object.values(useWorkspace.getState().threads).find((entry) => entry.lifecycle?.relation === "side");
  expect(created).toBeDefined();
  expect(useUi.getState().sideChat).toBe(created?.id);
  expect(screen.getByRole("button", { name: created!.title })).toHaveAttribute("aria-pressed", "true");
  expect(wireWrites().map((call) => [call.method, call.path, call.body])).toEqual([
    ["POST", "/api/threads/t-done/fork", { side: true }],
  ]);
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

it("starts another side chat from the chips", async () => {
  const user = userEvent.setup();
  show([side("side-1")], null);
  await user.click(screen.getByRole("button", { name: "New side chat" }));
  await waitFor(() => expect(useUi.getState().sideChat).not.toBe("side-1"));
  expect(await screen.findByTestId("composer")).toHaveTextContent(`Composer for ${useUi.getState().sideChat}`);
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
  expect(dialog).toHaveTextContent("Its messages are removed. The thread is not changed.");
  await user.click(within(dialog).getByRole("button", { name: "Delete" }));
  expect(await screen.findByText("No side chat open")).toBeVisible();
  expect(useUi.getState().sideChat).toBeNull();
  expect(useWorkspace.getState().threads["side-delete"]).toBeUndefined();
  expect(useWorkspace.getState().threads["t-done"]).toBeDefined();
  expect(wireWrites()).toEqual([{ method: "DELETE", path: "/api/threads/side-delete" }]);
});

it("keeps the side chat when the delete is cancelled", async () => {
  const user = userEvent.setup();
  show([side("side-keep")], "side-keep");
  await user.click(screen.getByRole("button", { name: "Delete" }));
  const dialog = await screen.findByRole("dialog", { name: "Delete this side chat?" });
  await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
  expect(screen.queryByRole("dialog", { name: "Delete this side chat?" })).toBeNull();
  expect(screen.getByTestId("composer")).toHaveTextContent("Composer for side-keep");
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
