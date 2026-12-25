import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { api } from "../../../api/client";
import { pullsApi } from "../../../api/pulls";
import { createReposMock } from "../../../../mock/repos";
import type { Thread } from "../../../api/types";
import { installMockFetch } from "../../../test-support";
import { useConnection } from "../../../product/state/connection";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { setThreadChiefCommsMode, useCrewProfiles } from "../../crew";
import { useThreadPulls } from "../../pulls";
import { setReposApi } from "../../repos";
import { clearInitialThreadModes, rememberInitialThreadMode } from "../crew/useComposerCrew";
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

describe("Quiet Chief (comms only) toggle in ThreadHeaderMenu", () => {
  const readyProject = () => {
    const { global } = useCrewProfiles.getState();
    useCrewProfiles.setState({
      projects: {
        p: {
          projectId: "p", status: "ready", useGlobalDefaults: true, workMode: "isolated",
          maxParallelBots: global.maxParallelBots, checks: [], roles: global.roles, defaultThreadMode: "team",
        },
      },
    });
  };

  it("toggles Quiet Chief via PUT /api/crew/threads/{id}/comms-mode, handles downgrade toast, and stays clean on failure", async () => {
    useConnection.setState({ crewPreview: true });
    clearInitialThreadModes();
    readyProject();
    useUi.setState({ toasts: [] });
    useWorkspace.setState({
      threads: { t: base },
      engines: { data: [{ id: "codex", name: "Codex", installed: true, capabilities: { mcp: true } } as never], loading: false, error: null },
    });
    let replyMode: "ok" | "downgrade" | "fail" = "ok";
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      if (String(input) === "/api/crew/threads/t/comms-mode" && init?.method === "PUT") {
        if (replyMode === "fail") {
          return new Response(JSON.stringify({ code: "forbidden", message: "Desktop required" }), { status: 403, headers: { "Content-Type": "application/json" } });
        }
        const body = JSON.parse(String(init.body)) as { mode: "standard" | "tool_only" | null };
        const downgraded = replyMode === "downgrade";
        return new Response(
          JSON.stringify({
            thread_id: "t", state: "idle", bots: [],
            chief_comms_mode: body.mode,
            effective_chief_comms_mode: downgraded ? "standard" : (body.mode ?? "standard"),
            chief_comms_downgrade_reason: downgraded ? "mcp_bridge_unavailable" : null,
          }),
          { status: 200, headers: { "Content-Type": "application/json" } },
        );
      }
      return new Response(JSON.stringify({ snooze_presets: [] }), { status: 200, headers: { "Content-Type": "application/json" } });
    });
    const onRefresh = vi.fn();
    try {
      const user = userEvent.setup();
      // Failed PUT (403) pushes error toast without mutating toggle state.
      replyMode = "fail";
      const view = render(<ThreadHeaderMenu thread={base} chiefComms={{ mode: null, effectiveMode: "standard", downgradeReason: null, onRefresh }} />);
      await user.click(screen.getByRole("button", { name: "Thread menu" }));
      await user.click(within(await screen.findByRole("menu", { name: "Thread menu" })).getByRole("menuitemcheckbox", { name: "Quiet Chief (comms only)" }));
      await waitFor(() => expect(useUi.getState().toasts.some((t) => /Couldn’t update Quiet Chief mode/.test(t.text))).toBe(true));
      await user.click(screen.getByRole("button", { name: "Thread menu" }));
      expect(within(await screen.findByRole("menu", { name: "Thread menu" })).getByRole("menuitemcheckbox", { name: "Quiet Chief (comms only)" })).toHaveAttribute("aria-checked", "false");

      // Successful PUT updates local fallback snapshot when onSnapshot is absent.
      replyMode = "ok";
      await user.click(within(await screen.findByRole("menu", { name: "Thread menu" })).getByRole("menuitemcheckbox", { name: "Quiet Chief (comms only)" }));
      await waitFor(() => expect(fetchSpy).toHaveBeenCalledWith("/api/crew/threads/t/comms-mode", expect.objectContaining({ method: "PUT", body: JSON.stringify({ mode: "tool_only" }) })));
      await waitFor(() => expect(onRefresh).toHaveBeenCalledOnce());
      await user.click(screen.getByRole("button", { name: "Thread menu" }));
      const checked = within(await screen.findByRole("menu", { name: "Thread menu" })).getByRole("menuitemcheckbox", { name: "Quiet Chief (comms only)" });
      expect(checked).toHaveAttribute("aria-checked", "true");
      expect(checked).toHaveTextContent("On · applies next turn");

      // Server-side downgrade response pushes explicit toast explaining why it stayed on Standard.
      useUi.setState({ toasts: [] });
      replyMode = "downgrade";
      const onSnapshot = vi.fn();
      view.rerender(<ThreadHeaderMenu thread={base} chiefComms={{ mode: null, effectiveMode: "standard", downgradeReason: null, onSnapshot, onRefresh }} />);
      await user.click(screen.getByRole("button", { name: "Thread menu" }));
      await user.click(within(await screen.findByRole("menu", { name: "Thread menu" })).getByRole("menuitemcheckbox", { name: "Quiet Chief (comms only)" }));
      await waitFor(() => expect(onSnapshot).toHaveBeenCalledOnce());
      expect(useUi.getState().toasts.some((t) => /MCP bridge is unavailable/.test(t.text))).toBe(true);

      // In-flight PUT from thread A must not mutate state or toast after switching to thread B.
      let resolveStale!: (res: Response) => void;
      fetchSpy.mockImplementationOnce(() => new Promise<Response>((resolve) => { resolveStale = resolve; }));
      useUi.setState({ toasts: [] });
      const staleSnapshot = vi.fn();
      view.rerender(<ThreadHeaderMenu thread={base} chiefComms={{ mode: null, effectiveMode: "standard", downgradeReason: null, onSnapshot: staleSnapshot }} />);
      await user.click(screen.getByRole("button", { name: "Thread menu" }));
      await user.click(within(await screen.findByRole("menu", { name: "Thread menu" })).getByRole("menuitemcheckbox", { name: "Quiet Chief (comms only)" }));
      view.rerender(<ThreadHeaderMenu thread={{ ...base, id: "t-other" }} chiefComms={{ mode: null, effectiveMode: "standard", downgradeReason: null, onSnapshot: staleSnapshot }} />);
      await act(async () => {
        resolveStale(new Response(JSON.stringify({ thread_id: "t", state: "idle", bots: [], chief_comms_mode: "tool_only", effective_chief_comms_mode: "standard", chief_comms_downgrade_reason: "engine_without_mcp" }), { status: 200, headers: { "Content-Type": "application/json" } }));
        await Promise.resolve();
      });
      expect(staleSnapshot).not.toHaveBeenCalled();
      expect(useUi.getState().toasts).toHaveLength(0);
      expect(setThreadChiefCommsMode).toBeTypeOf("function");
    } finally {
      fetchSpy.mockRestore();
      clearInitialThreadModes();
      useCrewProfiles.setState({ projects: {} });
      useConnection.setState({ crewPreview: false });
    }
  });

  it("disables Quiet Chief when engine lacks MCP, and hides on Solo, non-Ready, and worker/side threads", async () => {
    useConnection.setState({ crewPreview: true });
    clearInitialThreadModes();
    readyProject();
    useWorkspace.setState({
      threads: { t: { ...base, engine: "harness" } },
      engines: { data: [{ id: "harness", name: "Orbyn Harness", installed: true, capabilities: { mcp: false } } as never], loading: false, error: null },
    });
    try {
      const user = userEvent.setup();
      const first = render(<ThreadHeaderMenu thread={{ ...base, engine: "harness" }} />);
      await user.click(screen.getByRole("button", { name: "Thread menu" }));
      const item = within(await screen.findByRole("menu", { name: "Thread menu" })).getByRole("menuitemcheckbox", { name: "Quiet Chief (comms only)" });
      expect(item).toBeDisabled();
      expect(item).toHaveAttribute("aria-checked", "false");
      expect(item).toHaveTextContent("Uses Standard · engine lacks MCP");
      expect(item).toHaveAttribute("title", expect.stringMatching(/Requires MCP/));
      first.unmount();

      // Solo thread hides Quiet Chief toggle even on a Ready project.
      rememberInitialThreadMode("t", "solo");
      const solo = render(<ThreadHeaderMenu thread={base} />);
      await user.click(screen.getByRole("button", { name: "Thread menu" }));
      expect(within(await screen.findByRole("menu", { name: "Thread menu" })).queryByRole("menuitemcheckbox", { name: "Quiet Chief (comms only)" })).toBeNull();
      solo.unmount();
      clearInitialThreadModes();

      // Non-Ready project hides Quiet Chief toggle.
      useCrewProfiles.setState({ projects: {} });
      const unready = render(<ThreadHeaderMenu thread={base} />);
      await user.click(screen.getByRole("button", { name: "Thread menu" }));
      expect(within(await screen.findByRole("menu", { name: "Thread menu" })).queryByRole("menuitemcheckbox", { name: "Quiet Chief (comms only)" })).toBeNull();
      unready.unmount();

      // Worker / side threads hide Quiet Chief toggle even when project is Ready.
      readyProject();
      render(<ThreadHeaderMenu thread={child("side-1", false)} />);
      await user.click(screen.getByRole("button", { name: "Thread menu" }));
      expect(within(await screen.findByRole("menu", { name: "Thread menu" })).queryByRole("menuitemcheckbox", { name: "Quiet Chief (comms only)" })).toBeNull();
    } finally {
      clearInitialThreadModes();
      useCrewProfiles.setState({ projects: {} });
      useConnection.setState({ crewPreview: false });
    }
  });
});

describe("phone header actions in ThreadHeaderMenu", () => {
  it("surfaces Branch, Git… and Pull requests when phoneActions is passed and opens their flows", async () => {
    const user = userEvent.setup();
    const onOpenBranch = vi.fn();
    vi.spyOn(api, "branches").mockResolvedValue([{ name: "wt/mobile", current: true, remote: true }]);
    render(<ThreadHeaderMenu thread={base} phoneActions={{ branch: "wt/mobile", onOpenBranch }} />);

    await user.click(screen.getByRole("button", { name: "Thread menu" }));
    const menu = await screen.findByRole("menu", { name: "Thread menu" });
    const branchItem = within(menu).getByRole("menuitem", { name: "Branch" });
    expect(branchItem).toHaveTextContent("wt/mobile");
    await user.click(branchItem);
    expect(onOpenBranch).toHaveBeenCalledOnce();

    await user.click(screen.getByRole("button", { name: "Thread menu" }));
    const reopened = await screen.findByRole("menu", { name: "Thread menu" });
    const gitItem = within(reopened).getByRole("menuitem", { name: "Git…" });
    gitItem.focus();
    await user.keyboard("{ArrowRight}");
    const gitSub = await screen.findByRole("menu", { name: "Git…" });
    await waitFor(() => expect(within(gitSub).getByRole("menuitem", { name: "Commit" })).toBeEnabled());
    await user.click(within(gitSub).getByRole("menuitem", { name: "Commit" }));
    expect(await screen.findByRole("dialog")).toBeVisible();
    await user.keyboard("{Escape}");

    await user.click(screen.getByRole("button", { name: "Thread menu" }));
    const prMenu = await screen.findByRole("menu", { name: "Thread menu" });
    await user.click(within(prMenu).getByRole("menuitem", { name: "Pull requests" }));
    expect(await screen.findByRole("dialog", { name: "Pull requests" })).toBeVisible();
  });

  it("shows multi-repo PRs even while active_run is live, keeps focus inside sheet on unlink-last, and releases retained PRs", async () => {
    const user = userEvent.setup();
    useThreadPulls.setState({ byThread: {} });
    setReposApi(createReposMock({
      threads: {
        t: [
          { repo_id: "p", name: "app", branch: "main", added: 0, deleted: 0, trusted: true },
          { repo_id: "r2", name: "planner", branch: "feat/plan", added: 0, deleted: 0, trusted: true },
        ],
      },
    }));
    vi.spyOn(pullsApi, "linked").mockImplementation(async (_threadId, _signal, repoId) =>
      repoId === "r2"
        ? [{ number: 31, title: "Planner PR", state: "open", draft: false, head: "feat/plan", base: "main", author: "ada", updated_at: null, labels: [], review_state: null, url: "https://github.com/org/planner/pull/31", checks_state: "pass" }]
        : [],
    );
    const unlinkSpy = vi.spyOn(pullsApi, "unlink").mockImplementation(async () => {
      vi.mocked(pullsApi.linked).mockResolvedValue([]);
    });

    const running: Thread = {
      ...base,
      active_run: { id: "r-1", thread_id: "t", state: "running", error: null, started_at: "", ended_at: null } as unknown as Thread["active_run"],
    };
    const view = render(<ThreadHeaderMenu thread={running} phoneActions={{ branch: "main" }} />);
    await user.click(screen.getByRole("button", { name: "Thread menu" }));
    const menu = await screen.findByRole("menu", { name: "Thread menu" });
    expect(within(menu).queryByRole("menuitem", { name: "Git…" })).toBeNull();
    await user.click(within(menu).getByRole("menuitem", { name: "Pull requests" }));

    const sheet = await screen.findByRole("dialog", { name: "Pull requests" });
    expect(await within(sheet).findByRole("button", { name: "planner #31 Planner PR" })).toBeVisible();
    await user.click(within(sheet).getByRole("button", { name: "Unlink #31" }));
    await waitFor(() => expect(unlinkSpy).toHaveBeenCalledWith("t", 31, "r2"));
    await waitFor(() => expect(within(sheet).queryByRole("button", { name: "planner #31 Planner PR" })).toBeNull());
    expect(within(sheet).getByRole("button", { name: /Link a pull request/ })).toHaveFocus();

    view.unmount();
    await waitFor(() => expect(useThreadPulls.getState().byThread["t"]).toBeUndefined());
    setReposApi(null);
  });

  it("shows multi-repo switcher and visible loading/error status inside phone Git… submenu", async () => {
    const user = userEvent.setup();
    setReposApi(createReposMock({
      threads: {
        t: [
          { repo_id: "p", name: "app", branch: "main", added: 0, deleted: 0, trusted: true },
          { repo_id: "r2", name: "planner", branch: "feat/plan", added: 0, deleted: 0, trusted: true },
        ],
      },
    }));
    let resolveBranches!: (v: { name: string; current: boolean; remote: boolean }[]) => void;
    const branchSpy = vi.spyOn(api, "branches")
      .mockImplementationOnce(() => new Promise((resolve) => { resolveBranches = resolve; }))
      .mockRejectedValueOnce(new Error("no git"));

    render(<ThreadHeaderMenu thread={base} phoneActions={{ branch: "main" }} />);
    await user.click(screen.getByRole("button", { name: "Thread menu" }));
    const menu = await screen.findByRole("menu", { name: "Thread menu" });
    const gitTrigger = await within(menu).findByRole("menuitem", { name: "Git…" });
    expect(gitTrigger).toHaveTextContent("app");
    gitTrigger.focus();
    await user.keyboard("{ArrowRight}");

    const sub = await screen.findByRole("menu", { name: "Git…" });
    expect(within(sub).getByRole("menuitem", { name: "Checking branches…" })).toBeDisabled();
    const plannerRadio = within(sub).getByRole("menuitemradio", { name: "planner" });
    await user.click(plannerRadio);
    await waitFor(() => expect(branchSpy).toHaveBeenCalledWith("t", expect.any(AbortSignal), "r2"));
    expect(await within(sub).findByRole("menuitem", { name: "Git isn’t available in this repository." })).toBeDisabled();
    resolveBranches([]);
    setReposApi(null);
  });
});
