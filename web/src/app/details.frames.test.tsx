import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../mock/api";
import * as fixtures from "../../mock/fixtures";
import { ApiFailure, api } from "../api/client";
import { pullsApi } from "../api/pulls";
import type { EngineTools, FileDiff, LocalServer, PullRequest, PullRequestDetail, ScheduledTask } from "../api/types";
import type { ProjectScript } from "../generated/ProjectScript";
import { useThreadPulls } from "../features/pulls";
import * as threadApi from "../features/thread/api";
import { useExplorer } from "../features/workspace";
import { useUi } from "../product/state/ui";
import { installMockFetch, setViewportWidth } from "../test-support";
import "./routeScreens.test-support";
import { App } from "./App";

const wait = { timeout: 8000 };

const readFailed = () => new ApiFailure("internal", "Orbyn hit an internal error. Check the service log.", 500);

const readyTools = (): EngineTools => {
  const base = fixtures.engineTools("claude");
  return {
    ...base,
    groups: base.groups.map((group) => ({
      ...group,
      items: group.items.map((item) => ({ ...item, state: "ready", reason: undefined, sign_in_url: undefined })),
    })),
  };
};

const sampleDiff: FileDiff[] = [
  { path: "a.ts", status: "modified", additions: 3, deletions: 1, patch: "" },
  { path: "b.ts", status: "modified", additions: 1, deletions: 2, patch: "" },
];

const sampleTask = (threadId: string): ScheduledTask => ({
  id: "task-1",
  project_id: "p-app",
  thread_id: threadId,
  name: "Nightly check",
  prompt: "Run checks",
  engine: "claude",
  schedule: { kind: "fixed_time", every_minutes: null, time: "18:00", weekdays: [], utc_offset_minutes: 0, only_on_success: false },
  enabled: true,
  signature: null,
  has_secret: false,
  filters: [],
  dedupe: null,
  max_age_seconds: null,
  timestamp_path: null,
  next_run_at: "2026-11-01T18:00:00Z",
  last_run_at: null,
  last_status: "never",
  created_at: "2026-11-01T00:00:00Z",
});

const pull142: PullRequest = {
  number: 142,
  title: "Fix login redirect",
  url: "https://github.com/acme/orbyn/pull/142",
  state: "open",
  head: "fix/login",
  base: "main",
  author: "ada",
  draft: false,
  updated_at: null,
  labels: [],
  review_state: null,
  checks_state: "pass",
};

const pull142Detail: PullRequestDetail = {
  pull: pull142,
  body: "",
  checks: null,
  comments: null,
  mergeable: "mergeable",
  reviewers: [],
  head_sha: null,
  base_sha: null,
  additions: null,
  deletions: null,
  changed_files: null,
  maintainer_can_modify: null,
  auto_merge: false,
};

const sampleScript = (name: string, command: string): ProjectScript => ({
  id: null,
  name,
  command,
  icon: null,
  run_on_worktree_create: false,
  async: false,
  run_on_settle: false,
  preview_url: null,
  auto_open_preview: false,
});

const sampleScripts: ProjectScript[] = [
  sampleScript("dev", "vite --port 5173"),
  sampleScript("typecheck", "tsc --noEmit"),
  sampleScript("lint", "eslint ."),
  sampleScript("build", "vite build"),
];

const hasChevron = (element: Element | null) => Boolean(element?.querySelector("svg:last-child:not(:first-child)"));
const threadMenu = () => screen.findByRole("button", { name: "Thread menu" }, wait);
const openDetails = async (user: ReturnType<typeof userEvent.setup>) => {
  const button = await threadMenu();
  await user.click(button);
  await user.click(await screen.findByRole("menuitem", { name: "Details" }));
  return button;
};

let mock: MockApi;

beforeEach(() => {
  mock = installMockFetch();
  useExplorer.getState().reset();
  useThreadPulls.setState({ byThread: {} });
  useUi.getState().setPrefs({ welcomeDone: true });
  useUi.setState({ panelOpen: false, terminalOpen: false, workspaceLayout: "reading" });
  window.location.hash = "#/threads/t-done";
});

afterEach(() => {
  vi.restoreAllMocks();
});

it("details-panel: opens from the header Details button as a tab in Thread context with the default rows in order (Usage off), chevrons on actionable rows, Not reported Limits, no collapse control, and opens Changes", async () => {
  setViewportWidth(1400);
  useUi.setState({ workspaceLayout: "console" });
  const user = userEvent.setup();
  vi.spyOn(api, "diff").mockResolvedValue(sampleDiff);
  vi.spyOn(pullsApi, "linked").mockResolvedValue([pull142]);
  vi.spyOn(pullsApi, "watches").mockResolvedValue([]);
  vi.spyOn(pullsApi, "detail").mockResolvedValue(pull142Detail);
  vi.spyOn(threadApi, "listScheduledTasks").mockResolvedValue([sampleTask("t-done")]);
  vi.spyOn(api, "threadTools").mockResolvedValue(readyTools());
  vi.spyOn(threadApi, "listThreadServers").mockResolvedValue([{ port: 5173, pid: 101, process: "vite", in_checkout: true }]);
  vi.spyOn(threadApi, "listThreadScripts").mockResolvedValue({ path: "orbyn.toml", file: null, problem: null, scripts: sampleScripts });

  const { container } = render(<App />);
  await openDetails(user);

  const panel = await screen.findByRole("complementary", { name: "Thread context" });
  const card = await within(panel).findByRole("group", { name: "Thread details" });
  expect(container.querySelector(".details-panel")).toContainElement(card);
  expect(screen.queryByRole("dialog", { name: "Thread details" })).toBeNull();
  expect(screen.getByRole("tab", { name: "Details" })).toHaveAttribute("aria-selected", "true");
  expect(within(card).queryByRole("button", { name: /Collapse card|Expand card/ })).toBeNull();

  expect(await within(card).findByText("Branch", {}, wait)).toBeInTheDocument();
  expect(await within(card).findByText("#142", {}, wait)).toBeInTheDocument();
  expect(await within(card).findByText("localhost:5173", {}, wait)).toBeInTheDocument();
  expect(await within(card).findByText("4 scripts", {}, wait)).toBeInTheDocument();
  const labels = [...card.querySelectorAll(".dl")].map((label) => label.textContent ?? "");
  expect(labels).toEqual([
    "Branch",
    "Changes",
    "Pull requests",
    "Automations",
    "Tools",
    "Local servers",
    "Limits",
    "Scripts",
    "Engine",
    "Open in an outside editor",
  ]);
  expect(within(card).queryByText("Usage")).toBeNull();
  expect(within(card).getByText("Limits").closest(".drow")).toHaveTextContent("Not reported");
  expect(await within(card).findByText("+4", {}, wait)).toBeInTheDocument();
  expect(await within(card).findByText("1 task", {}, wait)).toBeInTheDocument();
  for (const name of [/^Changes/, /^Pull requests/, /^Automations/, /^Tools/, /^Scripts/]) {
    expect(hasChevron(within(card).getByRole("button", { name }))).toBe(true);
  }
  expect(hasChevron(within(card).getByRole("button", { name: /^Local servers/ }))).toBe(false);

  await openDetails(user);
  await waitFor(() => expect(screen.queryByRole("complementary", { name: "Thread context" })).toBeNull());

  await openDetails(user);
  const reopened = await screen.findByRole("group", { name: "Thread details" });
  await user.click(within(reopened).getByRole("button", { name: /^Changes/ }));
  expect(useUi.getState().panelOpen).toBe(true);
  expect(useUi.getState().panelTab).toBe("diff");
  expect(screen.getByRole("tab", { name: "Changes" })).toHaveAttribute("aria-selected", "true");
  expect(screen.getByRole("tab", { name: "Details" })).toHaveAttribute("aria-selected", "false");
});

it("thread-details-reading: in the Reading layout Details opens as the Details tab inside Thread context", async () => {
  setViewportWidth(1400);
  const user = userEvent.setup();
  const { container } = render(<App />);
  await threadMenu();
  expect(screen.getByRole("button", { name: "Git" })).toBeVisible();
  await openDetails(user);
  const panel = await screen.findByRole("complementary", { name: "Thread context" });
  expect(panel).toHaveAttribute("data-mode", "docked");
  const card = await within(panel).findByRole("group", { name: "Thread details" });
  expect(container.querySelector(".details-panel")).toContainElement(card);
  expect(screen.queryByRole("dialog", { name: "Thread details" })).toBeNull();
  expect(screen.getByRole("tab", { name: "Details" })).toHaveAttribute("aria-selected", "true");
  const labels = [...card.querySelectorAll(".dl")].map((label) => label.textContent ?? "");
  for (const label of ["Changes", "Pull requests", "Limits"]) expect(labels).toContain(label);
  expect(within(card).getByText("Limits").closest(".drow")).toHaveTextContent("Not reported");
});

it("details-panel-loading: keeps labels while loading, waits 400 ms before showing still bars on Pull requests and Local servers without holding up the other rows, and shows no bars when filled sooner", async () => {
  setViewportWidth(1400);
  useUi.setState({ workspaceLayout: "console" });
  const pullResolvers: Array<(rows: PullRequest[]) => void> = [];
  const serverResolvers: Array<(rows: LocalServer[]) => void> = [];
  vi.spyOn(pullsApi, "linked").mockImplementation(() => new Promise<PullRequest[]>((resolve) => pullResolvers.push(resolve)));
  vi.spyOn(pullsApi, "watches").mockResolvedValue([]);
  vi.spyOn(threadApi, "listThreadServers").mockImplementation(() => new Promise<LocalServer[]>((resolve) => serverResolvers.push(resolve)));
  vi.spyOn(api, "diff").mockResolvedValue(sampleDiff);
  vi.spyOn(threadApi, "listScheduledTasks").mockResolvedValue([sampleTask("t-done")]);
  vi.spyOn(api, "threadTools").mockResolvedValue(readyTools());
  vi.spyOn(threadApi, "listThreadScripts").mockResolvedValue({ path: "orbyn.toml", file: null, problem: null, scripts: sampleScripts });

  const slowView = render(<App />);
  try {
    const button = await threadMenu();
    await waitFor(() => expect(useExplorer.getState().worktrees["p-app"]?.data).toBeTruthy(), wait);
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    fireEvent.click(button);
    fireEvent.click(screen.getByRole("menuitem", { name: "Details" }));
    const card = screen.getByRole("group", { name: "Thread details" });

    // Before 400 ms: labels stay, filled rows render at once, and loading rows show no skeleton bar.
    await act(() => vi.advanceTimersByTimeAsync(300));
    expect(card.querySelectorAll(".sk")).toHaveLength(0);
    for (const label of ["Branch", "Changes", "Pull requests", "Automations", "Tools", "Local servers", "Limits", "Scripts", "Open in an outside editor"]) {
      expect(within(card).getByText(label)).toBeInTheDocument();
    }
    expect(within(card).getByText("+4")).toBeInTheDocument();
    expect(within(card).getByText("−3")).toBeInTheDocument();
    expect(within(card).getByText("· 2 files", { exact: false })).toBeInTheDocument();
    expect(within(card).getByText("1 task")).toBeInTheDocument();
    expect(within(card).getByText("10 ready")).toBeInTheDocument();
    expect(within(within(card).getByRole("button", { name: "Tools" })).getByText("Claude Code")).toBeInTheDocument();
    expect(within(card).getByText("Not reported")).toBeInTheDocument();
    expect(within(card).getByText("4 scripts")).toBeInTheDocument();
    expect(within(card).getByText("dev · typecheck · lint · build")).toBeInTheDocument();
    expect(within(card).getByText("Pull requests").closest(".drow")).toHaveAttribute("aria-busy", "true");
    expect(within(card).getByText("Local servers").closest(".drow")).toHaveAttribute("aria-busy", "true");

    // Past 400 ms: still grey bars appear on Pull requests (70 px) and Local servers (96 px).
    await act(() => vi.advanceTimersByTimeAsync(150));
    expect(card.querySelectorAll(".sk")).toHaveLength(2);
    expect(within(card).getByText("Pull requests").closest(".drow")?.querySelector<HTMLElement>(".sk")?.style.width).toBe("70px");
    expect(within(card).getByText("Local servers").closest(".drow")?.querySelector<HTMLElement>(".sk")?.style.width).toBe("96px");

    // Local servers finishes while Pull requests is still waiting on the network.
    for (const resolve of serverResolvers) resolve([]);
    await act(() => vi.advanceTimersByTimeAsync(10));
    expect(within(card).getByText("None running")).toBeInTheDocument();
    expect(card.querySelectorAll(".sk")).toHaveLength(1);

    for (const resolve of pullResolvers) resolve([]);
    await act(() => vi.advanceTimersByTimeAsync(10));
    expect(within(card).getByText("No pull request yet")).toBeInTheDocument();
    expect(card.querySelectorAll(".sk")).toHaveLength(0);
  } finally {
    slowView.unmount();
    vi.useRealTimers();
  }

  // A card whose reads finish before 400 ms never shows the still bars.
  useThreadPulls.setState({ byThread: {} });
  useUi.setState({ panelOpen: false, panelTab: null, layouts: {} });
  vi.spyOn(pullsApi, "linked").mockResolvedValue([]);
  vi.spyOn(threadApi, "listThreadServers").mockResolvedValue([]);
  const fastView = render(<App />);
  try {
    const button = await threadMenu();
    await waitFor(() => expect(useExplorer.getState().worktrees["p-app"]?.data).toBeTruthy(), wait);
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    fireEvent.click(button);
    fireEvent.click(screen.getByRole("menuitem", { name: "Details" }));
    const card = screen.getByRole("group", { name: "Thread details" });
    await act(() => vi.advanceTimersByTimeAsync(500));
    expect(card.querySelector(".sk")).toBeNull();
    expect(within(card).getByText("No pull request yet")).toBeInTheDocument();
    expect(within(card).getByText("None running")).toBeInTheDocument();
  } finally {
    fastView.unmount();
    vi.useRealTimers();
  }
});

it("details-panel-empty: shows quiet empty words with no chevron for rows with nothing to show", async () => {
  setViewportWidth(1400);
  useUi.setState({ workspaceLayout: "console" });
  const user = userEvent.setup();
  vi.spyOn(api, "diff").mockResolvedValue([]);
  vi.spyOn(threadApi, "listThreadServers").mockResolvedValue([]);
  vi.spyOn(threadApi, "listThreadScripts").mockResolvedValue({ path: null, file: null, problem: null, scripts: [] });
  vi.spyOn(threadApi, "listScheduledTasks").mockResolvedValue([]);
  vi.spyOn(pullsApi, "linked").mockResolvedValue([]);
  vi.spyOn(pullsApi, "watches").mockResolvedValue([]);
  vi.spyOn(api, "threadTools").mockResolvedValue({ ...fixtures.engineTools("claude"), reported: false, groups: [], not_reported: [] });

  render(<App />);
  await openDetails(user);
  const card = await screen.findByRole("group", { name: "Thread details" });

  expect(screen.getByRole("tab", { name: "Details" })).toHaveAttribute("aria-selected", "true");
  expect(await within(card).findByText("Branch", {}, wait)).toBeInTheDocument();
  expect(await within(card).findByText("No changes", {}, wait)).toBeInTheDocument();
  expect(hasChevron(within(card).getByRole("button", { name: /^Changes/ }))).toBe(false);

  expect(await within(card).findByText("No pull request yet", {}, wait)).toBeInTheDocument();
  expect(within(card).getByRole("button", { name: "Open a pull request" })).toBeInTheDocument();
  expect(within(card).getByRole("button", { name: "Link by number" })).toBeInTheDocument();
  expect(hasChevron(within(card).getByText("Pull requests").closest(".dmain"))).toBe(false);

  expect(await within(card).findByText("None on this thread", {}, wait)).toBeInTheDocument();
  expect(hasChevron(within(card).getByText("Automations").closest(".dmain"))).toBe(false);

  expect(await within(card).findByText("Shown once this engine has run", {}, wait)).toBeInTheDocument();
  expect(hasChevron(within(card).getByRole("button", { name: "Tools" }))).toBe(true);

  expect(within(card).getByText("None running")).toBeInTheDocument();
  expect(hasChevron(within(card).getByText("Local servers").closest(".dmain"))).toBe(false);

  expect(within(card).getByText("Limits").closest(".drow")).toHaveTextContent("Not reported");
  expect(hasChevron(within(card).getByText("Limits").closest(".dmain"))).toBe(false);

  expect(within(card).getByText("None in this project")).toBeInTheDocument();
  expect(hasChevron(within(card).getByText("Scripts").closest(".dmain"))).toBe(false);
  expect(within(card).getByText("Open in an outside editor")).toBeInTheDocument();
});

it("details-panel-error: keeps the tab selected and loaded rows when reads fail, shows one error row with Try again, and restores the rows on retry", async () => {
  setViewportWidth(1400);
  useUi.setState({ workspaceLayout: "console" });
  const user = userEvent.setup();
  const diff = vi.spyOn(api, "diff").mockRejectedValue(readFailed());
  const servers = vi.spyOn(threadApi, "listThreadServers").mockRejectedValue(readFailed());
  const scripts = vi.spyOn(threadApi, "listThreadScripts").mockRejectedValue(readFailed());
  vi.spyOn(pullsApi, "linked").mockResolvedValue([pull142]);
  vi.spyOn(pullsApi, "watches").mockResolvedValue([]);
  vi.spyOn(pullsApi, "detail").mockResolvedValue(pull142Detail);
  vi.spyOn(threadApi, "listScheduledTasks").mockResolvedValue([sampleTask("t-done")]);
  vi.spyOn(api, "threadTools").mockResolvedValue(readyTools());

  render(<App />);
  await openDetails(user);
  const card = await screen.findByRole("group", { name: "Thread details" });

  const alert = await within(card).findByRole("alert", {}, wait);
  expect(alert).toHaveTextContent("Couldn’t read the details.");
  expect(within(alert).getByRole("button", { name: "Try again" })).toBeEnabled();
  expect(within(card).getAllByRole("alert")).toHaveLength(1);
  expect(within(card).queryByText("Changes")).toBeNull();
  expect(within(card).queryByText("Local servers")).toBeNull();
  expect(within(card).queryByText("Scripts")).toBeNull();

  // Tab and loaded rows stay as they were.
  expect(screen.getByRole("tab", { name: "Details" })).toHaveAttribute("aria-selected", "true");
  expect(await within(card).findByText("Branch", {}, wait)).toBeInTheDocument();
  expect(await within(card).findByText("#142", {}, wait)).toBeInTheDocument();
  expect(within(card).getByText("Open")).toBeInTheDocument();
  expect(await within(card).findByText("1 task", {}, wait)).toBeInTheDocument();
  expect(await within(card).findByText("10 ready", {}, wait)).toBeInTheDocument();
  expect(within(within(card).getByRole("button", { name: "Tools" })).getByText("Claude Code")).toBeInTheDocument();
  expect(within(card).getByText("Limits").closest(".drow")).toHaveTextContent("Not reported");
  expect(await within(card).findByText("Open in an outside editor", {}, wait)).toBeInTheDocument();

  diff.mockResolvedValue([]);
  servers.mockResolvedValue([]);
  scripts.mockResolvedValue({ path: null, file: null, problem: null, scripts: [] });
  await user.click(within(alert).getByRole("button", { name: "Try again" }));
  await waitFor(() => expect(within(card).queryByRole("alert")).toBeNull());
  expect(within(card).getByText("No changes")).toBeInTheDocument();
  expect(within(card).getByText("None running")).toBeInTheDocument();
  expect(within(card).getByText("None in this project")).toBeInTheDocument();
});

it("details-panel-many-servers: shows count, first three addresses and +N more, opens the full submenu, and hides Stop for servers outside this checkout", async () => {
  setViewportWidth(1400);
  useUi.setState({ workspaceLayout: "console" });
  const user = userEvent.setup();
  const servers: LocalServer[] = [
    { port: 5173, pid: 101, process: "vite", in_checkout: true },
    { port: 3000, pid: 102, process: "node", in_checkout: true },
    { port: 6006, pid: 103, process: "storybook", in_checkout: false },
    { port: 4001, pid: 104, process: "node", in_checkout: true },
    { port: 4002, pid: 105, process: "node", in_checkout: false },
    { port: 4003, pid: 106, process: "node", in_checkout: true },
    { port: 4004, pid: 107, process: "node", in_checkout: true },
  ];
  vi.spyOn(threadApi, "listThreadServers").mockResolvedValue(servers);
  const stop = vi.spyOn(threadApi, "stopThreadServer").mockResolvedValue(undefined);

  render(<App />);
  await openDetails(user);
  const card = await screen.findByRole("group", { name: "Thread details" });

  expect(await within(card).findByText("7 running", {}, wait)).toBeInTheDocument();
  expect(within(card).getByText("localhost:5173 · :3000 · :6006 · +4 more")).toBeInTheDocument();
  const row = within(card).getByRole("button", { name: /^Local servers/ });
  expect(hasChevron(row)).toBe(true);

  await user.click(row);
  const menu = await screen.findByRole("menu", { name: "Local servers" });
  expect(within(menu).getAllByRole("menuitem").map((item) => item.textContent)).toEqual(servers.map((server) => `localhost:${server.port}`));

  await user.click(within(menu).getByRole("menuitem", { name: "localhost:6006" }));
  const outsideSub = await screen.findByRole("menu", { name: "localhost:6006" });
  expect(within(outsideSub).getAllByRole("menuitem").map((item) => item.textContent)).toEqual(["Open", "Copy"]);
  expect(within(outsideSub).queryByRole("menuitem", { name: "Stop" })).toBeNull();

  await user.click(within(menu).getByRole("menuitem", { name: "localhost:3000" }));
  const insideSub = await screen.findByRole("menu", { name: "localhost:3000" });
  expect(within(insideSub).getAllByRole("menuitem").map((item) => item.textContent)).toEqual(["Open", "Copy", "Stop"]);
  await user.click(within(insideSub).getByRole("menuitem", { name: "Stop" }));
  expect(stop).toHaveBeenCalledWith("t-done", 102);
});

it("details-panel-tools-not-reported: shows Not reported by OpenCode on the row and Tools tab without an error, Couldn’t read on a failed reporting engine, and Shown once this engine has run before a run", async () => {
  setViewportWidth(1400);
  useUi.setState({ workspaceLayout: "console" });
  const user = userEvent.setup();
  mock.setEngines([...fixtures.engines, { ...fixtures.engines[2]!, id: "opencode", name: "OpenCode" }]);
  const openCodeThread = await api.createThread({
    project_id: "p-app",
    engine: "opencode",
    model: null,
    title: "Fix login redirect",
    worktree: null,
    skill_profile: null,
  });
  window.location.hash = `#/threads/${openCodeThread.id}`;
  const toolsSpy = vi.spyOn(api, "threadTools").mockRejectedValue(new ApiFailure("unsupported", "This engine does not report its tools.", 422));

  const openCodeView = render(<App />);
  await openDetails(user);
  const card = await screen.findByRole("group", { name: "Thread details" });
  const toolsRow = await within(card).findByRole("button", { name: "Tools" }, wait);
  expect(await within(toolsRow).findByText("Not reported by OpenCode", {}, wait)).toBeInTheDocument();
  expect(within(toolsRow).queryByText(/Not reported yet/)).toBeNull();
  expect(within(toolsRow).queryByText("Couldn’t read")).toBeNull();
  expect(within(card).queryByRole("alert")).toBeNull();
  expect(hasChevron(toolsRow)).toBe(true);

  await user.click(toolsRow);
  expect(useUi.getState().panelOpen).toBe(true);
  expect(useUi.getState().panelTab).toBe("tools");
  expect(screen.getByRole("tab", { name: "Tools" })).toHaveAttribute("aria-selected", "true");
  expect(await screen.findByRole("heading", { name: "Not reported by OpenCode" }, wait)).toBeInTheDocument();
  expect(screen.getByText(/OpenCode doesn’t list its tools to Orbyn/)).toBeInTheDocument();
  openCodeView.unmount();

  // An engine expected to report that failed shows Couldn't read instead.
  useThreadPulls.setState({ byThread: {} });
  window.location.hash = "#/threads/t-tools";
  toolsSpy.mockRejectedValue(new ApiFailure("engine_failed", "Claude Code did not answer.", 500));
  const failedView = render(<App />);
  await openDetails(user);
  const failedRow = await within(await screen.findByRole("group", { name: "Thread details" })).findByRole("button", { name: "Tools" }, wait);
  expect(await within(failedRow).findByText("Couldn’t read", {}, wait)).toBeInTheDocument();
  expect(within(failedRow).queryByText(/Not reported by/)).toBeNull();
  failedView.unmount();

  // Before an engine that reports has run, the row says Shown once this engine has run.
  useThreadPulls.setState({ byThread: {} });
  window.location.hash = "#/threads/t-summary-work";
  toolsSpy.mockResolvedValue({ ...fixtures.engineTools("claude"), reported: false, groups: [], not_reported: [] });
  render(<App />);
  await openDetails(user);
  const unrunRow = await within(await screen.findByRole("group", { name: "Thread details" })).findByRole("button", { name: "Tools" }, wait);
  expect(await within(unrunRow).findByText("Shown once this engine has run", {}, wait)).toBeInTheDocument();
});

it("details-panel-narrow: keeps Branch tooltip in the overlay panel at 640 px with Escape close, and opens in the sheet with Back to thread below 600 px", async () => {
  setViewportWidth(640);
  useUi.setState({ workspaceLayout: "console" });
  const user = userEvent.setup();
  const longBranch = "feature/very-long-branch-name-that-truncates-in-narrow-popover";
  const narrowThread = await api.createThread({
    project_id: "p-app",
    engine: "claude",
    model: null,
    title: "Fix login redirect",
    worktree: longBranch,
    skill_profile: null,
  });
  const longCwd = narrowThread.cwd;
  window.location.hash = `#/threads/${narrowThread.id}`;
  vi.spyOn(api, "branches").mockResolvedValue([{ name: longBranch, current: true, remote: false }]);

  const narrowView = render(<App />);
  await openDetails(user);
  const panel = await screen.findByRole("complementary", { name: "Thread context" });
  expect(panel).toHaveAttribute("data-mode", "overlay");
  const card = await within(panel).findByRole("group", { name: "Thread details" });
  expect(screen.queryByRole("dialog", { name: "Thread details" })).toBeNull();
  const branchRow = await within(card).findByRole("button", { name: `Branch ${longBranch}` }, wait);
  expect(branchRow).toHaveAttribute("title", `${longBranch} · ${longCwd}`);
  expect(within(branchRow).getByText(longBranch)).toBeInTheDocument();
  expect(within(branchRow).getByText(longCwd)).toBeInTheDocument();

  // jsdom cannot lay out overflow ellipsis; verify the ellipsis rules on .details-panel in the stylesheet.
  const css = readFileSync(join(process.cwd(), "src/styles/thread-panels.css"), "utf8");
  expect(css).toMatch(/\.details-panel \.drow \.dv \.mono,\s*\.details-panel \.drow \.dv small:not\(\.wrap\) \{\s*overflow:\s*hidden;\s*text-overflow:\s*ellipsis;\s*white-space:\s*nowrap;/);
  const detailsCss = readFileSync(join(process.cwd(), "src/styles/detailsCard.css"), "utf8");
  expect(detailsCss).toMatch(/\.drow \.pillx\s*\{[^}]*min-height:\s*22px;\s*height:\s*auto;/);
  expect(detailsCss).toMatch(/\.drow \.dl\s*\{[^}]*flex:\s*none;\s*white-space:\s*nowrap;/);
  expect(detailsCss).toMatch(/\.drow \.dv\s*\{[^}]*flex:\s*1 1 auto;\s*[^}]*min-width:\s*0;/);
  expect(detailsCss).toMatch(/\.drow \.dv \.row1\s*\{[^}]*overflow:\s*hidden;/);
  expect(detailsCss).toMatch(/\.drow \.dv \.row1 > \*\s*\{[^}]*overflow:\s*hidden;\s*text-overflow:\s*ellipsis;\s*white-space:\s*nowrap;/);

  await user.keyboard("{Escape}");
  await waitFor(() => expect(screen.queryByRole("complementary", { name: "Thread context" })).toBeNull());
  narrowView.unmount();

  // Below 600 px it opens in the full-screen panel sheet with Back to thread and zero bottom-sheet grabber.
  useThreadPulls.setState({ byThread: {} });
  useUi.setState({ panelOpen: false, panelTab: null });
  setViewportWidth(500);
  render(<App />);
  await openDetails(user);
  const sheet = await screen.findByRole("complementary", { name: "Thread context" });
  expect(sheet).toHaveAttribute("data-mode", "sheet");
  expect(within(sheet).getByRole("group", { name: "Thread details" })).toBeInTheDocument();
  expect(sheet.querySelector(".details-grab")).toBeNull();
  expect(screen.queryByRole("dialog", { name: "Thread details" })).toBeNull();

  await user.click(within(sheet).getByRole("button", { name: "Back to thread" }));
  await waitFor(() => expect(screen.queryByRole("complementary", { name: "Thread context" })).toBeNull());
});
