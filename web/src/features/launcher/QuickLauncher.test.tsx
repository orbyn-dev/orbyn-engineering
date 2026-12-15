import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { Approval, Project, RunState, Thread } from "../../api/types";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import {
  DEFAULT_QUICK_LAUNCHER_SHORTCUT,
  installLauncherTransport,
  resetLauncherShellForTests,
  resetQuickLauncherRuntimeForTests,
  useQuickLauncher,
  type LauncherTransport,
} from "./index";
import { QuickLauncher } from "./QuickLauncher";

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
  last_run_state: null,
  created_at: updatedAt,
  updated_at: updatedAt,
  scratch: false,
});

const makeApproval = (threadId: string): Approval => ({
  id: `a-${threadId}`,
  thread_id: threadId,
  run_id: `r-${threadId}`,
  kind: "command",
  summary: "Approve",
  detail: {},
  state: "pending",
  decided_by: null,
  decided_at: null,
  created_at: minsAgo(2),
  via: null,
});

beforeEach(() => {
  useUi.setState({ draftProject: "p1" });
  useWorkspace.setState({
    projects: {
      data: [makeProject("p1", "orbyn-engineering"), makeProject("p2", "orbyn-planner")],
      error: null,
      loading: false,
    },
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

it("quick-launcher: draws New (last used first, selected), Running, Needs you, keyboard ↑ ↓ ↵ Esc navigation", async () => {
  useWorkspace.setState({
    threads: {
      t1: makeThread("t1", "Fix login redirect", "p1", minsAgo(14), "running"),
      t2: makeThread("t2", "Crew: usage report", "p2", minsAgo(3), "running"),
      t3: makeThread("t3", "Project icon picker", "p1", minsAgo(2), "awaiting_approval"),
    },
    approvals: { data: [makeApproval("t3")], error: null, loading: false },
  });

  const onFocusThread = vi.fn();
  const onNewThread = vi.fn();
  const onClose = vi.fn();
  const user = userEvent.setup();

  const scrollCalls: Array<ScrollIntoViewOptions | boolean | undefined> = [];
  const origScrollIntoView = Element.prototype.scrollIntoView;
  Element.prototype.scrollIntoView = function (arg?: boolean | ScrollIntoViewOptions) {
    scrollCalls.push(arg);
  };
  try {
    render(<QuickLauncher now={NOW} onFocusThread={onFocusThread} onNewThread={onNewThread} onClose={onClose} />);
    const dialog = screen.getByRole("dialog", { name: "Quick launcher" });
    const input = within(dialog).getByRole("combobox");
    const listbox = within(dialog).getByRole("listbox", { name: "Quick launcher options" });
    expect(input).toHaveAttribute("placeholder", "Find a chat or start a new one");
    expect(input).toHaveAttribute("aria-controls", listbox.id);

    const firstNew = within(listbox).getByRole("option", { name: /New chat in orbyn-engineering/ });
    expect(firstNew).toHaveAttribute("data-active", "true");
    expect(firstNew).toHaveAttribute("aria-selected", "true");
    expect(input).toHaveAttribute("aria-activedescendant", firstNew.id);
    expect(within(dialog).getByText("↵ Open")).toBeVisible();
    expect(within(dialog).getByText("↑ ↓ Move")).toBeVisible();
    expect(within(dialog).getByText("Esc Close")).toBeVisible();

    // ArrowDown moves selection, updates aria-activedescendant + scrollIntoView, Enter opens the selected row.
    await user.keyboard("{ArrowDown}{ArrowDown}{Enter}");
    expect(onFocusThread).toHaveBeenCalledWith("t2");
    expect(scrollCalls).toContainEqual({ block: "nearest" });

    // Pressing Enter on first row opens new-thread composer in that project.
    await user.keyboard("{ArrowUp}{ArrowUp}{Enter}");
    expect(onNewThread).toHaveBeenCalledWith("p1", null);

    await user.keyboard("{Escape}");
    expect(onClose).toHaveBeenCalledTimes(1);
  } finally {
    Element.prototype.scrollIntoView = origScrollIntoView;
  }
});

it("quick-launcher-results: typing filters on title and project name, selects first match above New row carrying typed text", async () => {
  useWorkspace.setState({
    threads: {
      t1: makeThread("t1", "Fix login redirect", "p1", minsAgo(14), "running"),
      t2: makeThread("t2", "Crew: usage report", "p2", minsAgo(3), "running"),
    },
  });

  const onFocusThread = vi.fn();
  const onNewThread = vi.fn();
  const user = userEvent.setup();

  render(<QuickLauncher now={NOW} onFocusThread={onFocusThread} onNewThread={onNewThread} />);
  const dialog = screen.getByRole("dialog", { name: "Quick launcher" });
  const input = within(dialog).getByRole("combobox");

  await user.type(input, "login");
  expect(within(dialog).getByText("Chats")).toBeVisible();
  const match = within(dialog).getByRole("option", { name: /Fix login redirect/ });
  expect(match).toHaveAttribute("data-active", "true");
  expect(match).toHaveAttribute("aria-selected", "true");
  expect(within(dialog).queryByRole("option", { name: /Crew: usage report/ })).toBeNull();

  const newRow = within(dialog).getByRole("option", { name: /New chat · “login” in orbyn-engineering/ });
  expect(newRow).toBeVisible();

  await user.keyboard("{ArrowDown}{Enter}");
  expect(onNewThread).toHaveBeenCalledWith("p1", "login");

  await user.clear(input);
  await user.type(input, "planner{Enter}");
  expect(onFocusThread).toHaveBeenCalledWith("t2");
});

it("quick-launcher-empty: omits Running and Needs you and shows muted line while keeping New rows", () => {
  render(<QuickLauncher now={NOW} />);
  const dialog = screen.getByRole("dialog", { name: "Quick launcher" });
  expect(within(dialog).queryByText("Running")).toBeNull();
  expect(within(dialog).queryByText("Needs you")).toBeNull();
  expect(within(dialog).getByText("No chats need attention.")).toBeVisible();
  expect(within(dialog).getByRole("option", { name: /New chat in orbyn-engineering/ })).toBeVisible();
  expect(within(dialog).getByRole("option", { name: /New chat in orbyn-planner/ })).toBeVisible();
});

it("resets query, resets active selection, and refocuses input on quick_launcher://opened and window focus", async () => {
  useWorkspace.setState({
    threads: {
      t1: makeThread("t1", "Fix login redirect", "p1", minsAgo(14), "running"),
    },
  });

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

  const user = userEvent.setup();
  render(<QuickLauncher now={NOW} />);
  await waitFor(() => expect(listeners.has("quick_launcher://opened")).toBe(true));

  const dialog = screen.getByRole("dialog", { name: "Quick launcher" });
  const input = within(dialog).getByRole("combobox");
  await user.type(input, "login");
  await user.keyboard("{ArrowDown}");
  expect(input).toHaveValue("login");
  expect(within(dialog).getByRole("option", { name: /New chat · “login”/ })).toHaveAttribute("aria-selected", "true");

  // Reopening clears the stale query, restores row 0 selection, and focuses the input.
  input.blur();
  listeners.get("quick_launcher://opened")?.(null);
  await waitFor(() => expect(input).toHaveValue(""));
  expect(input).toHaveFocus();
  expect(within(dialog).getByRole("option", { name: /New chat in orbyn-engineering/ })).toHaveAttribute("aria-selected", "true");

  // Focusing the window also resets stale filter/selection state.
  await user.type(input, "login");
  expect(input).toHaveValue("login");
  input.blur();
  window.dispatchEvent(new Event("focus"));
  await waitFor(() => expect(input).toHaveValue(""));
  expect(input).toHaveFocus();
  expect(within(dialog).getByRole("option", { name: /New chat in orbyn-engineering/ })).toHaveAttribute("aria-selected", "true");
});


it("keeps IME confirmation local and allows closing without launching a chat", async () => {
  const onClose = vi.fn();
  const onNewThread = vi.fn();
  const user = userEvent.setup();
  render(<QuickLauncher now={NOW} onClose={onClose} onNewThread={onNewThread} />);
  const input = screen.getByRole("combobox");
  fireEvent.keyDown(input, { key: "Enter", isComposing: true });
  fireEvent.keyDown(input, { key: "Escape", isComposing: true });
  expect(onNewThread).not.toHaveBeenCalled();
  expect(onClose).not.toHaveBeenCalled();
  await user.click(screen.getByRole("button", { name: "Close quick launcher" }));
  expect(onClose).toHaveBeenCalledOnce();
});
