import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { Approval, LimitsOverview, Project, RunState, Thread } from "../../api/types";
import { useWorkspace } from "../../product/state/workspace";
import {
  DEFAULT_QUICK_LAUNCHER_SHORTCUT,
  installLauncherTransport,
  resetLauncherShellForTests,
  resetQuickLauncherRuntimeForTests,
  useQuickLauncher,
  type LauncherTransport,
} from "./index";
import { MenubarPopover } from "./MenubarPopover";

const NOW = new Date("2026-12-06T14:32:00Z").getTime();
const minsAgo = (m: number) => new Date(NOW - m * 60_000).toISOString();

const makeProject = (id: string, name: string): Project => ({
  id,
  name,
  path: `/repo/${name}`,
  trusted: true,
  is_git: true,
  created_at: "2026-11-01T00:00:00Z",
  managed: false,
  scratch: false,
});

const makeThread = (
  id: string,
  title: string,
  projectId: string,
  updatedAt: string,
  runState: RunState | null,
  lastRunState: RunState | null = null,
): Thread => ({
  id,
  project_id: projectId,
  title,
  engine: "codex",
  model: null,
  cwd: "/repo",
  worktree: null,
  skill_profile: null,
  active_run: runState
    ? { id: `r-${id}`, thread_id: id, state: runState, error: null, started_at: updatedAt, ended_at: null }
    : null,
  last_run_state: lastRunState,
  created_at: updatedAt,
  updated_at: updatedAt,
  scratch: false,
});

const makeApproval = (threadId: string): Approval => ({
  id: `a-${threadId}`,
  thread_id: threadId,
  run_id: `r-${threadId}`,
  kind: "command",
  summary: "Run tests",
  detail: {},
  state: "pending",
  decided_by: null,
  decided_at: null,
  created_at: minsAgo(2),
  via: null,
});

beforeEach(() => {
  useWorkspace.setState({
    projects: { data: [makeProject("p1", "orbyn-engineering"), makeProject("p2", "orbyn-planner")], error: null, loading: false },
    threads: {},
    approvals: { data: [], error: null, loading: false },
  });
});

afterEach(() => {
  resetQuickLauncherRuntimeForTests();
  resetLauncherShellForTests();
  installLauncherTransport(null);
  vi.restoreAllMocks();
});

it("menubar-popover: draws Needs you, Running, today's Finished (capped at 3), plan usage, footer, and zero inline approve controls", async () => {
  useWorkspace.setState({
    threads: {
      t1: makeThread("t1", "Project icon picker", "p1", minsAgo(2), "awaiting_approval"),
      t2: makeThread("t2", "Fix login redirect", "p1", minsAgo(14), "running"),
      t3: makeThread("t3", "Crew: usage report", "p2", minsAgo(3), "running"),
      t4: makeThread("t4", "Usage cost filters", "p1", minsAgo(60), null, "completed"),
      t5: makeThread("t5", "Second finished", "p1", minsAgo(70), null, "completed"),
      t6: makeThread("t6", "Third finished", "p2", minsAgo(80), null, "completed"),
      t7: makeThread("t7", "Fourth finished capped", "p2", minsAgo(90), null, "completed"),
    },
    approvals: { data: [makeApproval("t1")], error: null, loading: false },
  });

  const limits: LimitsOverview = {
    pooled: [],
    unavailable: [],
    engines: [
      {
        engine: "codex",
        checked_at: minsAgo(1),
        limits: {},
        plan: "Pro",
        windows: [{ id: "secondary", label: "Weekly limit", used_percent: 38, window_minutes: 10080, resets_at: null }],
      },
    ],
  };

  const onFocusThread = vi.fn();
  const onOpenOrbyn = vi.fn();
  const onNewThread = vi.fn();
  const onQuit = vi.fn();
  const user = userEvent.setup();

  render(
    <MenubarPopover
      platform="macos"
      shortcutRegistered={true}
      loadLimits={async () => limits}
      now={NOW}
      onFocusThread={onFocusThread}
      onOpenOrbyn={onOpenOrbyn}
      onNewThread={onNewThread}
      onQuit={onQuit}
    />,
  );

  const dialog = screen.getByRole("dialog", { name: "Orbyn menu" });
  expect(within(dialog).getByText("2 running · 1 needs you")).toBeVisible();
  expect(within(dialog).getByText("Needs you")).toBeVisible();
  expect(within(dialog).getByText("Running")).toBeVisible();
  expect(within(dialog).getByText("Finished")).toBeVisible();
  expect(within(dialog).getByText("orbyn-engineering · Waiting for approval")).toBeVisible();
  expect(within(dialog).getByText("orbyn-engineering · Running")).toBeVisible();
  expect(within(dialog).getByText("orbyn-planner · Running")).toBeVisible();
  expect(within(dialog).getByText("Usage cost filters")).toBeVisible();
  expect(within(dialog).queryByText("Fourth finished capped")).toBeNull();
  expect(within(dialog).queryByRole("button", { name: /Approve/i })).toBeNull();
  expect(within(dialog).queryByRole("button", { name: /Answer/i })).toBeNull();

  await waitFor(() => expect(within(dialog).getByText("Pro · 38% of weekly limit")).toBeVisible());

  expect(within(dialog).queryByRole("button", { name: /Open quick launcher/ })).toBeNull();
  await user.click(within(dialog).getByRole("button", { name: /Project icon picker/ }));
  expect(onFocusThread).toHaveBeenCalledWith("t1");

  await user.click(within(dialog).getByRole("button", { name: /Open Orbyn/ }));
  expect(onOpenOrbyn).toHaveBeenCalledTimes(1);
  await user.click(within(dialog).getByRole("button", { name: /New thread/ }));
  expect(onNewThread).toHaveBeenCalledTimes(1);
  await user.click(within(dialog).getByRole("button", { name: /Quit Orbyn/ }));
  expect(onQuit).toHaveBeenCalledTimes(1);
});

it("menubar-popover-empty: shows muted empty line, Free / local engines when local-only, and keeps Finished and footer", async () => {
  useWorkspace.setState({
    threads: {
      t4: makeThread("t4", "Usage cost filters", "p1", minsAgo(60), null, "completed"),
    },
  });

  render(
    <MenubarPopover
      platform="windows"
      shortcutRegistered={true}
      loadLimits={async () => ({ pooled: [], engines: [], unavailable: [] })}
      now={NOW}
    />,
  );

  const dialog = screen.getByRole("dialog", { name: "Orbyn menu" });
  expect(within(dialog).getByText("Nothing is running")).toBeVisible();
  expect(within(dialog).getByText("No thread is running or waiting for you.")).toBeVisible();
  expect(within(dialog).getByText("Finished")).toBeVisible();
  expect(within(dialog).getByText("Usage cost filters")).toBeVisible();
  await waitFor(() => expect(within(dialog).getByText("Free / local engines")).toBeVisible());
  expect(within(dialog).getByText("Ctrl+O")).toBeVisible();
  expect(within(dialog).getByText("Ctrl+N")).toBeVisible();
  expect(within(dialog).getByText("Ctrl+Q")).toBeVisible();
});

it("quick-launcher-shortcut-failed (popover): adds Open quick launcher row displaying no shortcut when unregistered", async () => {
  const onOpenQuickLauncher = vi.fn();
  const user = userEvent.setup();

  render(
    <MenubarPopover
      platform="macos"
      shortcutRegistered={false}
      usageText="Pro · 38% of weekly limit"
      now={NOW}
      onOpenQuickLauncher={onOpenQuickLauncher}
    />,
  );

  const dialog = screen.getByRole("dialog", { name: "Orbyn menu" });
  const row = within(dialog).getByRole("button", { name: /Open quick launcher/ });
  expect(row).toHaveTextContent("no shortcut");
  await user.click(row);
  expect(onOpenQuickLauncher).toHaveBeenCalledTimes(1);
});

it("refreshes plan usage on menubar://opened and window focus, aborting prior in-flight requests", async () => {
  const listeners = new Map<string, (payload: unknown) => void>();
  const transport: LauncherTransport = {
    invoke: async () => ({
      supported: true,
      platform: "macos",
      shortcut: DEFAULT_QUICK_LAUNCHER_SHORTCUT,
      shortcut_registered: true,
      shortcut_message: null,
    }),
    listen: async (event, handler) => {
      listeners.set(event, handler);
      return () => {
        listeners.delete(event);
      };
    },
  };
  installLauncherTransport(transport);
  await useQuickLauncher.getState().start({ configure: false });

  const signals: AbortSignal[] = [];
  const resolvers: Array<(value: LimitsOverview) => void> = [];
  const loadLimits = vi.fn((signal?: AbortSignal) => {
    if (signal) signals.push(signal);
    return new Promise<LimitsOverview>((resolve) => {
      resolvers.push(resolve);
    });
  });

  render(<MenubarPopover platform="macos" shortcutRegistered={true} loadLimits={loadLimits} now={NOW} />);

  await waitFor(() => expect(listeners.has("menubar://opened")).toBe(true));
  expect(loadLimits).toHaveBeenCalledTimes(1);
  expect(signals[0]?.aborted).toBe(false);

  // Opening the popover again aborts the stale request and starts a fresh fetch.
  listeners.get("menubar://opened")?.(null);
  await waitFor(() => expect(loadLimits).toHaveBeenCalledTimes(2));
  expect(signals[0]?.aborted).toBe(true);
  expect(signals[1]?.aborted).toBe(false);

  resolvers[1]?.({
    pooled: [],
    unavailable: [],
    engines: [
      {
        engine: "codex",
        checked_at: minsAgo(1),
        limits: {},
        plan: "Pro",
        windows: [{ id: "secondary", label: "Weekly limit", used_percent: 42, window_minutes: 10080, resets_at: null }],
      },
    ],
  });
  await waitFor(() => expect(screen.getByText("Pro · 42% of weekly limit")).toBeVisible());

  // Focusing the popover window also refreshes plan usage.
  window.dispatchEvent(new Event("focus"));
  await waitFor(() => expect(loadLimits).toHaveBeenCalledTimes(3));
  resolvers[2]?.({ pooled: [], unavailable: [], engines: [] });
  await waitFor(() => expect(screen.getByText("Free / local engines")).toBeVisible());
});
