import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import * as fixtures from "../../../../mock/fixtures";
import { api } from "../../../api/client";
import * as settingsApi from "../api";
import type { TaskRun, Thread } from "../../../api/types";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { ScheduledTasksPage } from "./ScheduledTasks";
import { TaskView } from "./TaskView";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useWorkspace.setState({ threads: {} });
});

function worktreeThreads(): Record<string, Thread> {
  const base = fixtures.threads();
  const approval = base.find((thread) => thread.id === "t-approval")!;
  const done = base.find((thread) => thread.id === "t-done")!;
  const docsWt: Thread = {
    ...done,
    id: "t-wt-docs",
    title: "Refresh docs links",
    cwd: "/repo-wt/docs-refresh",
    worktree: {
      path: "/repo-wt/docs-refresh",
      branch: "wt/docs-refresh",
      base: "main",
    },
  };
  const archivedWt: Thread = {
    ...done,
    id: "t-wt-archived",
    title: "Retired branch",
    cwd: "/repo-wt/retired",
    worktree: {
      path: "/repo-wt/retired",
      branch: "wt/retired",
      base: "main",
    },
    lifecycle: done.lifecycle ? { ...done.lifecycle, archived_at: "2026-12-01T00:00:00Z" } : undefined,
  };
  return {
    [approval.id]: approval,
    [done.id]: done,
    [docsWt.id]: docsWt,
    [archivedWt.id]: archivedWt,
  };
}

function seedWorkspace(threads: Record<string, Thread> = worktreeThreads()) {
  useWorkspace.setState({
    projects: { data: fixtures.projects, error: null, loading: false },
    engines: { data: fixtures.engines, error: null, loading: false },
    threads,
  });
}

async function openNewTaskDialog() {
  window.location.hash = "#/settings/tasks";
  const user = userEvent.setup();
  render(<ScheduledTasksPage />);
  await waitFor(() => expect(screen.queryByText("Loading tasks")).toBeNull());
  await user.click(await screen.findByRole("button", { name: "New task" }));
  const dialog = await screen.findByRole("dialog", { name: "New scheduled task" });
  await user.type(within(dialog).getByRole("textbox", { name: "Name" }), "Morning checks");
  await user.type(within(dialog).getByRole("textbox", { name: "What should the agent do?" }), "Run checks.");
  return { user, dialog };
}

it("populates Checkout or worktree with Current checkout and project worktrees, and sends thread_id on create", async () => {
  seedWorkspace();
  installMockFetch();
  const { user, dialog } = await openNewTaskDialog();

  expect(dialog.querySelector("select")).toBeNull();
  const trigger = within(dialog).getByRole("button", { name: "Checkout or worktree" });
  expect(trigger).toHaveTextContent("Current checkout");

  await user.click(trigger);
  const listbox = screen.getByRole("listbox", { name: "Checkout or worktree" });
  const options = within(listbox).getAllByRole("option");
  expect(options.map((opt) => opt.querySelector(".native-select-option-label")?.textContent)).toEqual([
    "Current checkout",
    `${fixtures.projects[0]!.name} · approval-timeout`,
    `${fixtures.projects[0]!.name} · wt/docs-refresh`,
  ]);
  expect(options[2]?.querySelector(".native-select-option-desc")?.textContent).toContain(
    "/repo-wt/docs-refresh",
  );
  expect(within(listbox).queryByText(/wt\/retired/)).toBeNull();

  await user.click(options[2]!);
  expect(trigger).toHaveTextContent(`${fixtures.projects[0]!.name} · wt/docs-refresh`);
  expect(within(dialog).getByText(/Pinned to wt\/docs-refresh/)).toBeVisible();

  await user.click(within(dialog).getByRole("button", { name: "Save task" }));
  await waitFor(() => {
    const call = vi.mocked(fetch).mock.calls.find(([url, init]) => String(url) === "/api/tasks" && init?.method === "POST");
    expect(call).toBeDefined();
    expect(JSON.parse(String(call?.[1]?.body))).toMatchObject({
      project_id: "p-app",
      thread_id: "t-wt-docs",
    });
  });
});

it("supports keyboard navigation on Checkout or worktree and resets selection when switching projects", async () => {
  seedWorkspace();
  installMockFetch();
  const { user, dialog } = await openNewTaskDialog();

  const trigger = within(dialog).getByRole("button", { name: "Checkout or worktree" });
  trigger.focus();
  await user.keyboard("{ArrowDown}");
  const listbox = await screen.findByRole("listbox", { name: "Checkout or worktree" });
  expect(listbox).toBeVisible();
  await user.keyboard("{ArrowDown}{Enter}");
  expect(trigger).toHaveTextContent(`${fixtures.projects[0]!.name} · approval-timeout`);

  await user.click(within(dialog).getByRole("button", { name: "Project" }));
  await user.click(within(screen.getByRole("listbox")).getByRole("option", { name: fixtures.projects[1]!.name }));
  expect(trigger).toHaveTextContent("Current checkout");
});

it("preserves existing checkout binding when editing unrelated fields, even if threads are unloaded", async () => {
  seedWorkspace({});
  window.location.hash = "#/settings/tasks?task=task-review&edit=1";
  installMockFetch();
  const user = userEvent.setup();
  render(<ScheduledTasksPage />);

  const dialog = await screen.findByRole("dialog", { name: "Edit scheduled task" });
  const trigger = within(dialog).getByRole("button", { name: "Checkout or worktree" });
  expect(trigger).toHaveTextContent("Saved checkout binding");

  await user.type(within(dialog).getByRole("textbox", { name: "Name" }), " v2");
  await user.click(within(dialog).getByRole("button", { name: "Save changes" }));
  await waitFor(() => {
    const call = vi.mocked(fetch).mock.calls.find(([url, init]) => String(url).endsWith("/api/tasks/task-review") && init?.method === "PUT");
    expect(call).toBeDefined();
    expect(JSON.parse(String(call?.[1]?.body))).toMatchObject({
      name: "Daily review v2",
      thread_id: "t-approval",
    });
  });
});

it("updates or clears an existing checkout binding on edit", async () => {
  seedWorkspace();
  window.location.hash = "#/settings/tasks?task=task-review&edit=1";
  installMockFetch();
  const user = userEvent.setup();
  render(<ScheduledTasksPage />);

  const dialog = await screen.findByRole("dialog", { name: "Edit scheduled task" });
  const trigger = within(dialog).getByRole("button", { name: "Checkout or worktree" });
  expect(trigger).toHaveTextContent(`${fixtures.projects[0]!.name} · approval-timeout`);

  await user.click(trigger);
  await user.click(within(screen.getByRole("listbox")).getByRole("option", { name: /Current checkout/ }));
  await user.click(within(dialog).getByRole("button", { name: "Save changes" }));
  await waitFor(() => {
    const call = vi.mocked(fetch).mock.calls.find(([url, init]) => String(url).endsWith("/api/tasks/task-review") && init?.method === "PUT");
    expect(call).toBeDefined();
    const body = JSON.parse(String(call?.[1]?.body)) as Record<string, unknown>;
    expect("thread_id" in body).toBe(false);
  });
});

it("renders verified checkout and branch destinations in run history and distinguishes legacy runs", async () => {
  seedWorkspace();
  installMockFetch();
  const runs: TaskRun[] = [
    {
      id: "run-wt",
      task_id: "task-review",
      source: "schedule",
      started_at: "2026-12-20T09:00:00Z",
      ended_at: "2026-12-20T09:04:00Z",
      outcome: "completed",
      thread_id: "t-wt-docs",
      error: null,
      destination: {
        project_id: "p-app",
        cwd: "/repo-wt/docs-refresh",
        branch: "wt/docs-refresh",
      },
    },
    {
      id: "run-root",
      task_id: "task-review",
      source: "manual",
      started_at: "2026-12-19T09:00:00Z",
      ended_at: "2026-12-19T09:02:00Z",
      outcome: "completed",
      thread_id: "t-done",
      error: null,
      destination: {
        project_id: "p-app",
        cwd: "/repo",
        branch: null,
      },
    },
    {
      id: "run-legacy",
      task_id: "task-review",
      source: "schedule",
      started_at: "2026-12-18T09:00:00Z",
      ended_at: "2026-12-18T09:01:00Z",
      outcome: "completed",
      thread_id: "t-done",
      error: null,
    },
  ];
  vi.spyOn(api, "taskRuns").mockResolvedValue(runs);
  const task = fixtures.scheduledTasks()[0]!;

  render(<TaskView task={task} onBack={() => undefined} onEdit={() => undefined} />);
  const table = await screen.findByRole("table", { name: "Runs" });
  expect(within(table).getByRole("columnheader", { name: "Destination" })).toBeVisible();

  const rows = within(table).getAllByRole("row").slice(1);
  expect(rows).toHaveLength(3);

  const wtDest = within(rows[0]!).getAllByRole("cell")[3]!;
  expect(wtDest.querySelector("[data-destination-verified='true']")).not.toBeNull();
  expect(wtDest).toHaveTextContent(`Verified · ${fixtures.projects[0]!.name} · wt/docs-refresh`);
  expect(wtDest).toHaveTextContent("/repo-wt/docs-refresh");

  const rootDest = within(rows[1]!).getAllByRole("cell")[3]!;
  expect(rootDest.querySelector("[data-destination-verified='true']")).not.toBeNull();
  expect(rootDest).toHaveTextContent(`Verified · ${fixtures.projects[0]!.name}`);
  expect(rootDest).toHaveTextContent("/repo");

  const legacyDest = within(rows[2]!).getAllByRole("cell")[3]!;
  expect(legacyDest.querySelector("[data-destination-verified='false']")).not.toBeNull();
  expect(legacyDest).toHaveTextContent("Not recorded");
});

it("UX-169 & UX-259: surfaces checkout and access scope before Enable on task rows and insets missing task recovery", async () => {
  const threads = worktreeThreads();
  useWorkspace.setState({
    projects: { data: fixtures.projects, error: null, loading: false },
    engines: { data: fixtures.engines, error: null, loading: false },
    threads,
  });
  const base = fixtures.scheduledTasks();
  vi.spyOn(settingsApi, "listScheduledTasks").mockResolvedValue([
    { ...base[0]!, id: "task-wt", name: "Docs sync", project_id: fixtures.projects[0]!.id, thread_id: "t-wt-docs", permission_mode: "auto_edits", enabled: false },
    { ...base[0]!, id: "task-root", name: "Nightly audit", project_id: fixtures.projects[0]!.id, thread_id: null, permission_mode: "full_access", enabled: false },
  ]);
  installMockFetch();
  window.location.hash = "#/tasks";
  const view = render(<ScheduledTasksPage />);
  const table = await screen.findByRole("table", { name: "Tasks" });
  const rows = within(table).getAllByRole("row").slice(1);
  expect(rows[0]).toHaveTextContent(`${fixtures.projects[0]!.name} · wt/docs-refresh ·`);
  expect(rows[1]).toHaveTextContent(`${fixtures.projects[0]!.name} · Current checkout · Full access`);
  expect(within(rows[0]!).getByRole("switch", { name: "Enable Docs sync" })).not.toBeChecked();
  view.unmount();

  window.location.hash = "#/tasks?task=missing-id";
  const { container } = render(<ScheduledTasksPage />);
  expect(await screen.findByText("Task unavailable")).toBeVisible();
  const inset = container.querySelector(".tasks-body.tasks-missing");
  expect(inset).not.toBeNull();
  expect(within(inset as HTMLElement).getByRole("button", { name: "Back to scheduled tasks" })).toBeVisible();
});
