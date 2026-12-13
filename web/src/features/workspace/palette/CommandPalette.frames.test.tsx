import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { Project, PullListEntry, Thread } from "../../../api/types";
import { installMockFetch } from "../../../test-support";
import { useWorkspace } from "../../../product/state/workspace";
import { CommandPalette } from "./CommandPalette";

interface MessageHitJson {
  thread_id: string;
  thread_title: string;
  project_id: string;
  message_id: string;
  seq: number;
  role: string;
  ts: string;
  snippet: string;
}

const hoursAgo = (hours: number) => new Date(Date.now() - hours * 3_600_000).toISOString();

function makeProject(id: string, name: string): Project {
  return {
    id,
    name,
    path: `/repo/${name}`,
    trusted: true,
    is_git: true,
    created_at: "2026-11-01T00:00:00Z",
    managed: false,
    scratch: false,
  };
}

function makeThread(
  id: string,
  title: string,
  projectId: string,
  hoursOld: number,
  branch: string | null = null,
): Thread {
  const ts = hoursAgo(hoursOld);
  return {
    id,
    project_id: projectId,
    title,
    engine: "claude",
    model: null,
    cwd: "/repo",
    worktree: branch ? { path: `/repo/.worktrees/${id}`, branch, base: "main" } : null,
    skill_profile: null,
    active_run: null,
    last_run_state: null,
    created_at: ts,
    updated_at: ts,
    scratch: false,
  };
}

function makePull(projectId: string, number: number, title: string, head: string): PullListEntry {
  return {
    project_id: projectId,
    pull: {
      number,
      title,
      url: `https://example.com/pull/${number}`,
      state: "open",
      head,
      base: "main",
      author: "dev",
      draft: false,
      updated_at: hoursAgo(2),
      labels: [],
      review_state: null,
      checks_state: null,
    },
  };
}

function servePalette(pulls: PullListEntry[], hits: MessageHitJson[] = []) {
  const real = globalThis.fetch;
  const pullCalls: string[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.includes("/api/pulls")) {
        pullCalls.push(url);
        return Promise.resolve(new Response(JSON.stringify({ pulls, failed: [] }), { status: 200 }));
      }
      if (url.includes("/api/search/messages")) {
        return Promise.resolve(new Response(JSON.stringify({ hits, words: [], too_short: false }), { status: 200 }));
      }
      return real(input, init);
    }),
  );
  return pullCalls;
}

function expectFooterKeys(dialog: HTMLElement) {
  const footer = dialog.querySelector(".palette-foot")!;
  expect(footer).toHaveTextContent("↑↓ Navigate");
  expect(footer).toHaveTextContent("Enter Select");
  expect(footer).toHaveTextContent("Esc Close");
}

beforeEach(() => {
  installMockFetch();
  window.localStorage.clear();
  window.location.hash = "#/threads/frame-palette-thread";
});

it("palette: lists the actions, one row per settings section, then threads with their age, and names its keys in the footer", async () => {
  useWorkspace.setState({
    threads: {
      "frame-palette-thread": { id: "frame-palette-thread", project_id: "frame-palette-project", title: "Calendar feed token", cwd: "/repo", updated_at: new Date(Date.now() - 3 * 3_600_000).toISOString() },
    } as never,
  });
  render(<CommandPalette start="root" onClose={() => undefined} />);
  const dialog = await screen.findByRole("dialog");
  expect(within(dialog).getByRole("combobox")).toBeVisible();
  const list = dialog.querySelector<HTMLElement>("#palette-list")!;
  const rows = () => [...list.children].map((child) => child.textContent);
  await waitFor(() => expect(within(list).getByRole("button", { name: /Calendar feed token/ })).toBeVisible());
  expect([...list.querySelectorAll(".palette-group")].map((group) => group.textContent)).toEqual(["Actions", "Settings", "Threads"]);
  for (const action of ["Toggle theme", "New thread", "New thread in...", "Add project", "Restart agent session"]) {
    expect(within(list).getByRole("button", { name: action })).toBeVisible();
  }
  for (const section of ["General", "Appearance", "Chat", "Threads"]) {
    expect(within(list).getAllByRole("button", { name: new RegExp(`^${section}$`) }).length).toBeGreaterThan(0);
  }
  expect(within(list).getByRole("button", { name: /Calendar feed token/ })).toHaveTextContent("3h");
  expect(rows().length).toBeGreaterThan(5);
  expectFooterKeys(dialog);
});

it("palette-prs-title: lists matching open pull requests after Threads and before Messages, ordered with word-start titles first and without showing project or branch", async () => {
  useWorkspace.setState({
    projects: { data: [makeProject("p-app", "orbyn-engineering")], error: null, loading: false },
    threads: {
      "t-icon": makeThread("t-icon", "Project icon picker", "p-app", 25),
      "t-other": makeThread("t-other", "Calendar feed token", "p-app", 3),
    },
  });
  servePalette(
    [
      makePull("p-app", 139, "Project icon picker", "icon-picker-branch"),
      makePull("p-app", 151, "Icon sizes in the project list", "icon-sizes-branch"),
      makePull("p-app", 160, "Unrelated change", "other-branch"),
    ],
    [
      {
        thread_id: "t-icon",
        thread_title: "Project icon picker",
        project_id: "p-app",
        message_id: "m-1",
        seq: 1,
        role: "assistant",
        ts: hoursAgo(2),
        snippet: "The icon picker needs a fallback when a project has no icon",
      },
    ],
  );
  const user = userEvent.setup();
  render(<CommandPalette start="root" onClose={() => undefined} />);
  const dialog = await screen.findByRole("dialog");
  await user.type(within(dialog).getByRole("combobox"), "icon");
  const list = dialog.querySelector<HTMLElement>("#palette-list")!;
  await within(list).findByText("Messages");
  expect(within(list).getByRole("button", { name: /The icon picker needs a fallback when a project has no icon/ })).toBeVisible();
  expect([...list.querySelectorAll(".palette-group")].map((group) => group.textContent)).toEqual([
    "Threads",
    "Pull requests",
    "Messages",
  ]);
  const rowTexts = [...list.querySelectorAll("button")].map((button) => button.textContent);
  expect(rowTexts).toEqual([
    "Project icon pickerorbyn-engineering1d",
    "Icon sizes in the project list#151",
    "Project icon picker#139",
    "The icon picker needs a fallback when a project has no iconProject icon picker",
  ]);
  const prRow = within(list).getByRole("button", { name: /Icon sizes in the project list.*#151/ });
  expect(prRow).not.toHaveTextContent("orbyn-engineering");
  expect(prRow).not.toHaveTextContent("icon-sizes-branch");
  expect(within(list).queryByRole("button", { name: /#160/ })).toBeNull();
  expectFooterKeys(dialog);
});

it("palette-prs-project: finds pull requests and threads by project name and shows the project on threads, and requires every typed word", async () => {
  useWorkspace.setState({
    projects: {
      data: [makeProject("p-planner", "orbyn-planner"), makeProject("p-app", "orbyn-engineering")],
      error: null,
      loading: false,
    },
    threads: {
      "t-cal": makeThread("t-cal", "Calendar feed token", "p-planner", 3),
      "t-e2e": makeThread("t-e2e", "Flaky E2E shard", "p-planner", 5),
      "t-icon": makeThread("t-icon", "Project icon picker", "p-app", 25),
    },
  });
  servePalette([
    makePull("p-planner", 3, "Calendar feed token", "cal-feed"),
    makePull("p-app", 42, "Add approval timeouts", "approval-timeout"),
  ]);
  const user = userEvent.setup();
  render(<CommandPalette start="root" onClose={() => undefined} />);
  const dialog = await screen.findByRole("dialog");
  const field = within(dialog).getByRole("combobox");
  await user.type(field, "planner");
  const list = dialog.querySelector<HTMLElement>("#palette-list")!;
  await within(list).findByText("Pull requests");
  expect([...list.querySelectorAll(".palette-group")].map((group) => group.textContent)).toEqual(["Threads", "Pull requests"]);
  expect([...list.querySelectorAll("button")].map((button) => button.textContent)).toEqual([
    "Calendar feed tokenorbyn-planner3h",
    "Flaky E2E shardorbyn-planner5h",
    "Calendar feed token#3",
  ]);
  const prRow = within(list).getByRole("button", { name: /Calendar feed token.*#3/ });
  expect(prRow).not.toHaveTextContent("orbyn-planner");
  expect(prRow).not.toHaveTextContent("cal-feed");
  expect(within(list).queryByRole("button", { name: /#42/ })).toBeNull();
  expectFooterKeys(dialog);

  await user.type(field, " feed");
  expect(within(list).getByRole("button", { name: /Calendar feed token.*#3/ })).toBeVisible();
  expect(within(list).queryByRole("button", { name: /Flaky E2E shard/ })).toBeNull();
  await user.type(field, " missing");
  expect(await within(list).findByText("No results")).toBeVisible();
});

it("palette-prs-branch: finds pull requests and threads by head branch without showing the branch in the row", async () => {
  useWorkspace.setState({
    projects: { data: [makeProject("p-app", "orbyn-engineering")], error: null, loading: false },
    threads: {
      "t-login": makeThread("t-login", "Fix login redirect", "p-app", 1, "fix/login"),
      "t-cal": makeThread("t-cal", "Calendar feed token", "p-app", 3),
    },
  });
  servePalette([
    makePull("p-app", 142, "Return to the page people came from", "fix/login"),
    makePull("p-app", 42, "Add approval timeouts", "approval-timeout"),
  ]);
  const user = userEvent.setup();
  render(<CommandPalette start="root" onClose={() => undefined} />);
  const dialog = await screen.findByRole("dialog");
  await user.type(within(dialog).getByRole("combobox"), "fix/login");
  const list = dialog.querySelector<HTMLElement>("#palette-list")!;
  await within(list).findByText("Pull requests");
  expect([...list.querySelectorAll(".palette-group")].map((group) => group.textContent)).toEqual(["Threads", "Pull requests"]);
  expect([...list.querySelectorAll("button")].map((button) => button.textContent)).toEqual([
    "Fix login redirectorbyn-engineering · fix/login1h",
    "Return to the page people came from#142",
  ]);
  const prRow = within(list).getByRole("button", { name: /Return to the page people came from.*#142/ });
  expect(prRow).not.toHaveTextContent("fix/login");
  expect(prRow).not.toHaveTextContent("orbyn-engineering");
  expect(within(list).queryByRole("button", { name: /#42/ })).toBeNull();
  expectFooterKeys(dialog);
});

it("palette-prs-one-char: omits the Pull requests group, does not read pulls, and draws no hint on one typed character", async () => {
  useWorkspace.setState({
    projects: { data: [makeProject("p-app", "orbyn-engineering")], error: null, loading: false },
    threads: {
      "t-cal": makeThread("t-cal", "Calendar feed token", "p-app", 3),
      "t-e2e": makeThread("t-e2e", "Flaky E2E shard", "p-app", 5),
      "t-icon": makeThread("t-icon", "Project icon picker", "p-app", 25),
    },
  });
  const pullCalls = servePalette([makePull("p-app", 151, "Key icon sizes", "k-branch")]);
  const user = userEvent.setup();
  render(<CommandPalette start="root" onClose={() => undefined} />);
  const dialog = await screen.findByRole("dialog");
  await user.type(within(dialog).getByRole("combobox"), "k");
  const list = dialog.querySelector<HTMLElement>("#palette-list")!;
  expect(pullCalls).toHaveLength(0);
  expect([...list.querySelectorAll(".palette-group")].map((group) => group.textContent)).toEqual(["Settings", "Threads"]);
  expect(within(list).queryByText("Pull requests")).toBeNull();
  expect(within(list).getByRole("button", { name: "Keybindings" })).toBeVisible();
  expect(within(list).getByRole("button", { name: /Calendar feed token/ })).toHaveTextContent("3h");
  expect(within(list).getByRole("button", { name: /Flaky E2E shard/ })).toHaveTextContent("5h");
  expect(within(list).getByRole("button", { name: /Project icon picker/ })).toHaveTextContent("1d");
  expect(within(list).queryByRole("button", { name: /#151/ })).toBeNull();
  expect(list).not.toHaveTextContent(/two characters/i);
  expectFooterKeys(dialog);
});

it("palette-prs-empty: shows No results and keeps the footer when nothing matches, and draws a group only when it has rows", async () => {
  useWorkspace.setState({
    projects: { data: [makeProject("p-app", "orbyn-engineering")], error: null, loading: false },
    threads: {
      "t-cal": makeThread("t-cal", "Calendar feed token", "p-app", 3),
    },
  });
  servePalette([makePull("p-app", 42, "Add approval timeouts", "approval-timeout")]);
  const user = userEvent.setup();
  render(<CommandPalette start="root" onClose={() => undefined} />);
  const dialog = await screen.findByRole("dialog");
  const field = within(dialog).getByRole("combobox");
  const list = dialog.querySelector<HTMLElement>("#palette-list")!;

  await user.type(field, "zq");
  expect(await within(list).findByText("No results")).toBeVisible();
  expect(list.querySelectorAll(".palette-group")).toHaveLength(0);
  expect(list.querySelectorAll("button")).toHaveLength(0);
  expectFooterKeys(dialog);

  await user.clear(field);
  await user.type(field, "approval");
  await within(list).findByText("Pull requests");
  expect([...list.querySelectorAll(".palette-group")].map((group) => group.textContent)).toEqual(["Pull requests"]);
  expect(within(list).getByRole("button", { name: /Add approval timeouts.*#42/ })).toBeVisible();

  await user.clear(field);
  await user.type(field, "calendar");
  await within(list).findByText("Threads");
  expect([...list.querySelectorAll(".palette-group")].map((group) => group.textContent)).toEqual(["Threads"]);
  expect(within(list).getByRole("button", { name: /Calendar feed token/ })).toBeVisible();
});
