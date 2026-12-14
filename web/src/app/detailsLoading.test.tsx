import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import * as fixtures from "../../mock/fixtures";
import { api } from "../api/client";
import { pullsApi } from "../api/pulls";
import type { EngineTools, FileDiff, LocalServer, PullRequest, ScheduledTask } from "../api/types";
import type { ProjectScript } from "../generated/ProjectScript";
import { useThreadPulls } from "../features/pulls";
import * as threadApi from "../features/thread/api";
import { useExplorer } from "../features/workspace";
import { useUi } from "../product/state/ui";
import { installMockFetch, setViewportWidth } from "../test-support";
import "./routeScreens.test-support";
import { App } from "./App";

const wait = { timeout: 8000 };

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

const threadMenu = () => screen.findByRole("button", { name: "Thread menu" }, wait);

beforeEach(() => {
  installMockFetch();
  useExplorer.getState().reset();
  useThreadPulls.setState({ byThread: {} });
  useUi.getState().setPrefs({ welcomeDone: true });
  useUi.setState({ panelOpen: false, panelTab: null, terminalOpen: false, workspaceLayout: "console" });
  window.location.hash = "#/threads/t-done";
});

afterEach(() => {
  vi.restoreAllMocks();
});

it("keeps labels while loading, waits 400 ms before showing still bars on Pull requests and Local servers without holding up other rows, and shows no bars when filled sooner", async () => {
  setViewportWidth(1400);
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
