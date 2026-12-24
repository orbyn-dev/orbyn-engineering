import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { api } from "../../../api/client";
import type { Thread } from "../../../api/types";
import { installMockFetch } from "../../../test-support";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import * as actions from "../../workspace/sidebar/threadActions";
import * as clipboard from "../../../product/ui/copyText";
import { ArchivedBanner } from "../ThreadStates";
import { emptyLog } from "../../../product/timeline/projection";
import { familyOf, ThreadHeaderMenu } from "./ThreadHeaderMenu";
import { useThreadLogs } from "../../../product/state/threadLogs";
import * as transcriptExport from "../transcriptFile/exportAction";

vi.mock("../transcriptFile/exportAction", () => ({ startTranscriptExport: vi.fn() }));

vi.mock("../../workspace/sidebar/threadActions", async (original) => ({
  ...(await original<typeof import("../../workspace/sidebar/threadActions")>()),
  archiveThreads: vi.fn(),
  unarchiveThread: vi.fn(),
  settleThreads: vi.fn(),
  unsettleThreads: vi.fn(),
  snoozeThreads: vi.fn(),
  wakeThreads: vi.fn(),
}));

vi.mock("../../../product/ui/copyText", () => ({ copyText: vi.fn() }));

const base: Thread = { id: "t", project_id: "p", title: "Fix login", engine: "codex", model: null,
  cwd: "/work/app", worktree: null, skill_profile: null, scratch: false, active_run: null, last_run_state: "completed", created_at: "", updated_at: "",
  lifecycle: { pinned_at: null, archived_at: null, settled_at: null, snoozed_until: null, unread: false, auto_settle: null,
    position: 0, parent_thread_id: null, relation: null, permission_mode: "supervised" } };
const child = (id: string, running: boolean): Thread => ({
  ...base, id, title: id, active_run: running ? ({ id: `r-${id}`, thread_id: id, state: "running", error: null, started_at: "", ended_at: null } as unknown as Thread["active_run"]) : null,
  lifecycle: { ...base.lifecycle!, parent_thread_id: "t", relation: "side" },
});

const open = async (thread: Thread) => {
  const user = userEvent.setup();
  render(<ThreadHeaderMenu thread={thread} />);
  await user.click(screen.getByRole("button", { name: "Thread menu" }));
  return { user, menu: await screen.findByRole("menu", { name: "Thread menu" }) };
};

/** Every DELETE the page sent, in order, so a cancel can be told from a confirmed delete. */
const deletes = () =>
  vi.mocked(fetch).mock.calls.filter(([, init]) => init?.method === "DELETE").map(([url]) => String(url));

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
  vi.mocked(actions.archiveThreads).mockClear();
  vi.mocked(actions.unarchiveThread).mockClear();
  vi.mocked(clipboard.copyText).mockClear();
  vi.mocked(transcriptExport.startTranscriptExport).mockClear();
  useWorkspace.setState({ threads: { t: base } });
});

describe("the thread header menu", () => {
  const presets = [
    { label: "An hour", minutes: 60 },
    { label: "Later today", minutes: 240 },
    { label: "Tomorrow morning", minutes: 900 },
  ];
  beforeEach(() => {
    vi.spyOn(api, "settings").mockResolvedValue({ snooze_presets: presets } as never);
    vi.mocked(actions.settleThreads).mockClear();
    vi.mocked(actions.unsettleThreads).mockClear();
    vi.mocked(actions.snoozeThreads).mockClear();
    vi.mocked(actions.wakeThreads).mockClear();
  });

  it("does not read server settings while the menu stays closed", async () => {
    render(<ThreadHeaderMenu thread={base} />);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(api.settings).not.toHaveBeenCalled();

    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Thread menu" }));
    await screen.findByRole("menu", { name: "Thread menu" });
    await waitFor(() => expect(api.settings).toHaveBeenCalledOnce());
  });

  it("thread-header-menu: starts with Session, Linked threads, privacy toggle, Settle and Snooze…, then the existing items, and no other actions", async () => {
    const { menu } = await open(base);
    const names = within(menu).getAllByRole("menuitem").map((item) => item.textContent?.trim());
    expect(names).toEqual(["Session", "Linked threads", "Settle", "Snooze…", "Rename", "Copy folder path", "Export transcript", "Archive", "Delete thread"]);
    expect(within(menu).getByRole("menuitemcheckbox", { name: /Screen-sharing privacy mode/i })).toBeVisible();
    for (const absent of ["Copy link", "Open in new window", "Pin", "Fork", "Move to worktree", "Open in terminal"]) {
      expect(within(menu).queryByRole("menuitem", { name: absent })).toBeNull();
    }
  });

  it("labels the menu entry Session plan when Crew Preview is enabled", async () => {
    useConnection.setState({ crewPreview: true });
    try {
      const { menu } = await open(base);
      const names = within(menu).getAllByRole("menuitem").map((item) => item.textContent?.trim());
      expect(names[0]).toBe("Session plan");
      expect(names).not.toContain("Session");
    } finally {
      useConnection.setState({ crewPreview: false });
    }
  });

  it("includes Details, Terminal and Memory before a divider when provided, and exposes data-details-toggle on Thread menu", async () => {
    const onToggleDetails = vi.fn();
    const onToggleTerminal = vi.fn();
    const onOpenMemory = vi.fn();
    const user = userEvent.setup();
    render(
      <ThreadHeaderMenu
        thread={base}
        onToggleDetails={onToggleDetails}
        onToggleTerminal={onToggleTerminal}
        onOpenMemory={onOpenMemory}
      />,
    );
    const trigger = screen.getByRole("button", { name: "Thread menu" });
    expect(trigger).toHaveAttribute("data-details-toggle");
    await user.click(trigger);
    const menu = await screen.findByRole("menu", { name: "Thread menu" });
    const names = within(menu).getAllByRole("menuitem").map((item) => item.textContent?.trim());
    expect(names).toEqual([
      "Session", "Linked threads", "Details", "Terminal", "Memory", "Settle", "Snooze…", "Rename", "Copy folder path", "Export transcript", "Archive", "Delete thread",
    ]);
    const settle = within(menu).getByRole("menuitem", { name: "Settle" });
    expect(settle.previousElementSibling?.tagName).toBe("HR");

    await user.click(within(menu).getByRole("menuitem", { name: "Details" }));
    expect(onToggleDetails).toHaveBeenCalledOnce();

    await user.click(trigger);
    await user.click(within(await screen.findByRole("menu", { name: "Thread menu" })).getByRole("menuitem", { name: "Terminal" }));
    expect(onToggleTerminal).toHaveBeenCalledOnce();

    await user.click(trigger);
    await user.click(within(await screen.findByRole("menu", { name: "Thread menu" })).getByRole("menuitem", { name: "Memory" }));
    expect(onOpenMemory).toHaveBeenCalledOnce();
  });

  it("settles the thread, and offers Un-settle on a settled one", async () => {
    const { user, menu } = await open(base);
    await user.click(within(menu).getByRole("menuitem", { name: "Settle" }));
    expect(actions.settleThreads).toHaveBeenCalledWith([base]);
  });

  it("offers Un-settle and Wake in place of Settle and Snooze on a settled, snoozed thread", async () => {
    const both = { ...base, lifecycle: { ...base.lifecycle!, settled_at: "2026-11-03T00:00:00Z", snoozed_until: "2026-11-09T00:00:00Z" } };
    const { user, menu } = await open(both);
    expect(within(menu).queryByRole("menuitem", { name: "Settle" })).toBeNull();
    expect(within(menu).queryByRole("menuitem", { name: "Snooze…" })).toBeNull();
    await user.click(within(menu).getByRole("menuitem", { name: "Un-settle" }));
    expect(actions.unsettleThreads).toHaveBeenCalledWith([both]);
  });

  it("thread-header-menu-snooze: opens a Snooze… submenu from the Settings presets, by keyboard too, and snoozes with the same action as the row", async () => {
    const { user, menu } = await open(base);
    const snooze = within(menu).getByRole("menuitem", { name: "Snooze…" });
    expect(snooze).toHaveAttribute("aria-haspopup", "menu");
    snooze.focus();
    await user.keyboard("{ArrowRight}");
    const sub = await screen.findByRole("menu", { name: "Snooze…" });
    const labels = within(sub).getAllByRole("menuitem").map((item) => item.textContent ?? "");
    expect(labels).toHaveLength(3);
    expect(labels[0]).toMatch(/^An hour/);
    expect(labels[2]).toMatch(/^Tomorrow morning/);
    expect(labels[0]).toMatch(/^An hour \(.+\)$/);
    expect(labels[1]).toMatch(/^Later today \(.+\)$/);
    expect(within(sub).queryByRole("menuitem", { name: /Custom/ })).toBeNull();
    await user.click(within(sub).getAllByRole("menuitem")[1]!);
    expect(actions.snoozeThreads).toHaveBeenCalledTimes(1);
    const [threads, until] = vi.mocked(actions.snoozeThreads).mock.calls[0]!;
    expect(threads).toEqual([base]);
    expect((until as Date).getTime() - Date.now()).toBeGreaterThan(239 * 60_000);
    // Choosing a preset closes both menus.
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
  });

  it("exports the transcript between Copy folder path and Archive", async () => {
    const { user, menu } = await open(base);
    const exportItem = within(menu).getByRole("menuitem", { name: "Export transcript" });
    expect(exportItem).toBeEnabled();
    await user.click(exportItem);
    expect(transcriptExport.startTranscriptExport).toHaveBeenCalledWith(base);
  });

  it("copies the folder path", async () => {
    const { user, menu } = await open(base);
    await user.click(within(menu).getByRole("menuitem", { name: "Copy folder path" }));
    expect(clipboard.copyText).toHaveBeenCalledWith("/work/app", "Folder path copied");
  });

  it("archives a live thread", async () => {
    const { user, menu } = await open(base);
    await user.click(within(menu).getByRole("menuitem", { name: "Archive" }));
    expect(actions.archiveThreads).toHaveBeenCalledWith([base]);
  });

  it("offers Unarchive, not Archive, on an archived thread", async () => {
    const archived = { ...base, lifecycle: { ...base.lifecycle!, archived_at: "2026-11-03T00:00:00Z" } };
    const { user, menu } = await open(archived);
    expect(within(menu).queryByRole("menuitem", { name: "Archive" })).toBeNull();
    await user.click(within(menu).getByRole("menuitem", { name: "Unarchive" }));
    expect(actions.unarchiveThread).toHaveBeenCalledWith(archived);
  });

  it("cannot unarchive while the project folder is removed", async () => {
    const archived = { ...base, project_removed: true, lifecycle: { ...base.lifecycle!, archived_at: "2026-11-03T00:00:00Z" } };
    const { menu } = await open(archived);
    expect(within(menu).getByRole("menuitem", { name: "Unarchive" })).toBeDisabled();
  });

  it("will not delete while the thread or any side chat or child runs, and says why", async () => {
    useWorkspace.setState({ threads: { t: base, s1: child("s1", true) } });
    const { menu } = await open(base);
    const item = within(menu).getByRole("menuitem", { name: "Delete thread" });
    expect(item).toBeDisabled();
    expect(item).toHaveAttribute("title", expect.stringMatching(/side chats/));
    expect(familyOf(base, { t: base, s1: child("s1", false), g: { ...child("g", true), lifecycle: { ...base.lifecycle!, parent_thread_id: "s1" } } }).map((t) => t.id)).toEqual(["t", "s1", "g"]);
  });

  it("asks first, says side chats and children go too, and keeps the dialog open with the error when the service refuses", async () => {
    mock.fail("/api/threads/t", 1, 409, "thread_busy", "A thread in this family is running.");
    const { user, menu } = await open(base);
    await user.click(within(menu).getByRole("menuitem", { name: "Delete thread" }));
    const dialog = await screen.findByRole("dialog", { name: /Delete “Fix login”/ });
    expect(dialog).toHaveTextContent("Its messages, checkpoints, side chats, and child threads are deleted. Worktree changes stay.");
    await user.click(within(dialog).getByRole("button", { name: "Delete thread" }));
    await waitFor(() => expect(dialog).toHaveTextContent("A thread in this family is running."));
    expect(screen.getByRole("dialog", { name: /Delete “Fix login”/ })).toBeInTheDocument();
    expect(deletes()).toEqual(["/api/threads/t"]);
  });

  it("closes the dialog only after the delete succeeds", async () => {
    const { user, menu } = await open(base);
    await user.click(within(menu).getByRole("menuitem", { name: "Delete thread" }));
    await user.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Delete thread" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(deletes()).toEqual(["/api/threads/t"]);
  });

  it("sends no DELETE when the person cancels and only the selected thread's id when they confirm", async () => {
    const other: Thread = { ...base, id: "t-other", title: "Keep this thread" };
    useWorkspace.setState({ threads: { t: base, "t-other": other } });
    const { user, menu } = await open(base);

    await user.click(within(menu).getByRole("menuitem", { name: "Delete thread" }));
    const ask = await screen.findByRole("dialog", { name: /Delete “Fix login”/ });
    await user.click(within(ask).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(deletes()).toHaveLength(0);
    expect(useWorkspace.getState().threads["t"]).toEqual(base);

    await user.click(screen.getByRole("button", { name: "Thread menu" }));
    const again = await screen.findByRole("menu", { name: "Thread menu" });
    await user.click(within(again).getByRole("menuitem", { name: "Delete thread" }));
    const confirm = await screen.findByRole("dialog", { name: /Delete “Fix login”/ });
    await user.click(within(confirm).getByRole("button", { name: "Delete thread" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());

    expect(deletes()).toEqual(["/api/threads/t"]);
    expect(useWorkspace.getState().threads["t"]).toBeUndefined();
    expect(useWorkspace.getState().threads["t-other"]).toEqual(other);
  });
});

describe("the archived banner", () => {
  it("forks from the end of the thread", async () => {
    useThreadLogs.setState((state) => ({
      logs: { ...state.logs, t: { ...emptyLog, items: [{ kind: "message", key: "m", seq: 1, runId: "run-9", ts: "", role: "user", text: "hi", done: true }] } },
    }));
    const fork = vi.spyOn(api, "forkThread").mockResolvedValue({ ...base, id: "child" });
    render(<ArchivedBanner thread={base} />);
    await userEvent.click(screen.getByRole("button", { name: "Fork to new thread" }));
    expect(fork).toHaveBeenCalledWith("t", "run-9");
  });

  it("keeps its buttons out of the live region", () => {
    render(<ArchivedBanner thread={base} />);
    expect(screen.getByRole("status")).not.toContainElement(screen.getByRole("button", { name: "Unarchive" }));
  });
});

it("eng2-session: the Session menu entry reads only this thread’s plan and shows its cached evidence", async () => {
  const user = userEvent.setup();
  const thread = { ...base, id: "t-done", goal: { objective: "Check output", status: "active", tokens_used: null, token_budget: null, seconds_used: null } };
  useWorkspace.setState({ threads: { "t-done": thread } });
  const item = { key: "k", seq: 1, runId: null, ts: "" };
  useThreadLogs.setState({ logs: {
    "t-done": { ...emptyLog, items: [
      { ...item, kind: "diff", files: [{ path: "invoice.csv", additions: 2, deletions: 0 }] },
      { ...item, kind: "message", role: "user", text: "Read", done: true, attachments: [{ id: "a", name: "orders.csv", mime: "text/csv", size: 20 }] },
    ] },
    other: { ...emptyLog, items: [{ ...item, kind: "diff", files: [{ path: "other.csv", additions: 1, deletions: 0 }] }] },
  } });
  render(<ThreadHeaderMenu thread={thread} />);
  await user.click(screen.getByRole("button", { name: "Thread menu" }));
  await user.click(await screen.findByRole("menuitem", { name: "Session" }));
  const summary = await screen.findByLabelText("Session details");
  expect(summary).toHaveTextContent("Goal · Check output · active");
  expect(summary).toHaveTextContent("invoice.csv");
  expect(summary).toHaveTextContent("orders.csv");
  expect(summary).not.toHaveTextContent("other.csv");
  expect(summary).not.toHaveTextContent("Bots");
  expect(vi.mocked(fetch).mock.calls.map(([url]) => url)).toEqual(["/api/threads/t-done/session-plan"]);
});

it("gives .popup-menu enough vertical budget so Delete thread is not clipped on tall menus", () => {
  const css = readFileSync(join(process.cwd(), "src/product/ui/styles/popovers-toasts.css"), "utf8");
  expect(css).toMatch(/\.popup-menu\s*\{[^}]*max-height:\s*min\(520px,\s*calc\(100dvh - 16px\)\);/s);
});
