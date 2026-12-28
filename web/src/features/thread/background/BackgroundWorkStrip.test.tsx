import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PullRequest } from "../../../api/types";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import * as routeModule from "../../../product/state/route";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useUi } from "../../../product/state/ui";
import { emptyLog } from "../../../product/timeline/projection";
import * as familyApi from "../../family";
import { PRIMARY_REPO, repoKey, useThreadPulls } from "../../pulls";
import * as threadApi from "../api";
import { makeTestThread } from "../tests/threadFixtures";
import { BackgroundWorkLine } from "../view/ThreadStatusLines";
import { BackgroundWorkStrip } from "./BackgroundWorkStrip";
import { buildBackgroundWorkSummary, type BackgroundWorkSummary } from "./backgroundWorkModel";

const SAMPLE_SUMMARY: BackgroundWorkSummary = {
  totalCount: 4,
  summaryText: "2 subagents · 1 command · 1 PR",
  groups: [
    {
      kind: "subagents",
      label: "Subagents",
      count: 2,
      items: [
        {
          id: "bot:b1",
          group: "subagents",
          title: "Builder",
          subtitle: "Builder",
          statusLabel: "Building",
          tone: "running",
          target: { kind: "bot", botId: "b1" },
        },
        {
          id: "subagent:s1",
          group: "subagents",
          title: "Scout",
          subtitle: "claude-sonnet",
          statusLabel: "Working",
          tone: "running",
          target: { kind: "subagent", subagentId: "s1", agentThreadId: null, parentToolCallId: "tc-1" },
        },
      ],
    },
    {
      kind: "commands",
      label: "Background commands",
      count: 1,
      items: [
        {
          id: "task:bg-1",
          group: "commands",
          title: "npm run dev",
          subtitle: "web",
          statusLabel: "Running · 30s",
          tone: "running",
          target: { kind: "background_task", taskId: "bg-1", toolCallId: null, taskKind: "shell" },
        },
      ],
    },
    {
      kind: "pulls",
      label: "Watched pull requests",
      count: 1,
      items: [
        {
          id: "pull:primary:42",
          group: "pulls",
          title: "#42 Add strip",
          subtitle: "Watching · Open · feat/strip",
          statusLabel: "4 of 4 checks passed",
          tone: "pass",
          target: { kind: "pull", number: 42 },
        },
      ],
    },
  ],
};

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("BackgroundWorkStrip", () => {
  it("renders nothing when summary is null", () => {
    const { container } = render(<BackgroundWorkStrip summary={null} onSelectItem={vi.fn()} />);
    expect(container.firstChild).toBeNull();
  });

  it("renders a collapsed summary pill and expands into grouped items on click", () => {
    const onSelect = vi.fn();
    render(<BackgroundWorkStrip summary={SAMPLE_SUMMARY} onSelectItem={onSelect} />);

    const toggle = screen.getByRole("button", { name: "2 subagents · 1 command · 1 PR" });
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByRole("region", { name: "Background work" })).toBeNull();

    fireEvent.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "true");

    const region = screen.getByRole("region", { name: "Background work" });
    expect(within(region).getByRole("group", { name: "Subagents" })).toBeTruthy();
    expect(within(region).getByRole("group", { name: "Background commands" })).toBeTruthy();
    expect(within(region).getByRole("group", { name: "Watched pull requests" })).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: /npm run dev/i }));
    expect(onSelect).toHaveBeenCalledTimes(1);
    expect(onSelect).toHaveBeenCalledWith(SAMPLE_SUMMARY.groups[1]!.items[0]);
  });

  it("supports keyboard navigation across groups and Escape to collapse back to toggle", () => {
    render(<BackgroundWorkStrip summary={SAMPLE_SUMMARY} onSelectItem={vi.fn()} defaultExpanded />);

    const toggle = screen.getByRole("button", { name: "2 subagents · 1 command · 1 PR" });
    const region = screen.getByRole("region", { name: "Background work" });
    const first = screen.getByRole("button", { name: /Builder/i });
    const second = screen.getByRole("button", { name: /Scout/i });
    const third = screen.getByRole("button", { name: /npm run dev/i });
    const fourth = screen.getByRole("button", { name: /#42 Add strip/i });

    first.focus();
    expect(document.activeElement).toBe(first);

    fireEvent.keyDown(region, { key: "ArrowDown" });
    expect(document.activeElement).toBe(second);

    fireEvent.keyDown(region, { key: "ArrowDown" });
    expect(document.activeElement).toBe(third);

    fireEvent.keyDown(region, { key: "End" });
    expect(document.activeElement).toBe(fourth);

    fireEvent.keyDown(region, { key: "ArrowDown" });
    expect(document.activeElement).toBe(first);

    fireEvent.keyDown(region, { key: "ArrowUp" });
    expect(document.activeElement).toBe(fourth);

    fireEvent.keyDown(region, { key: "Home" });
    expect(document.activeElement).toBe(first);

    fireEvent.keyDown(region, { key: "Escape" });
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByRole("region", { name: "Background work" })).toBeNull();
    expect(document.activeElement).toBe(toggle);
  });

  it("handles Escape and ArrowDown directly from the expanded toggle pill", () => {
    render(<BackgroundWorkStrip summary={SAMPLE_SUMMARY} onSelectItem={vi.fn()} />);

    const toggle = screen.getByRole("button", { name: "2 subagents · 1 command · 1 PR" });
    toggle.focus();
    fireEvent.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "true");

    // ArrowDown from expanded toggle pill jumps focus to the first item
    fireEvent.keyDown(toggle, { key: "ArrowDown" });
    expect(document.activeElement).toBe(screen.getByRole("button", { name: /Builder/i }));

    // Focus toggle again and press Escape immediately to collapse
    toggle.focus();
    fireEvent.keyDown(toggle, { key: "Escape" });
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByRole("region", { name: "Background work" })).toBeNull();
    expect(document.activeElement).toBe(toggle);
  });

  it("resets expanded state to collapsed when summary transitions to null and returns", () => {
    const onSelect = vi.fn();
    const { rerender } = render(<BackgroundWorkStrip summary={SAMPLE_SUMMARY} onSelectItem={onSelect} />);

    fireEvent.click(screen.getByRole("button", { name: "2 subagents · 1 command · 1 PR" }));
    expect(screen.getByRole("region", { name: "Background work" })).toBeTruthy();

    rerender(<BackgroundWorkStrip summary={null} onSelectItem={onSelect} />);
    expect(screen.queryByRole("button", { name: "2 subagents · 1 command · 1 PR" })).toBeNull();

    rerender(<BackgroundWorkStrip summary={SAMPLE_SUMMARY} onSelectItem={onSelect} />);
    const toggle = screen.getByRole("button", { name: "2 subagents · 1 command · 1 PR" });
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByRole("region", { name: "Background work" })).toBeNull();
  });
});

describe("BackgroundWorkLine integration", () => {
  const thread = makeTestThread({
    id: "t-bg-1",
    project_id: "proj-1",
    title: "Test thread",
    engine: "codex",
  });

  beforeEach(() => {
    useThreadLogs.setState({ logs: {} });
    useThreadPulls.setState({ byThread: {} });
    useUi.setState({ panelOpen: false, panelTab: null });
    vi.spyOn(threadApi, "listThreadServers").mockResolvedValue([]);
  });

  const child = (id: string) => makeTestThread({
    id, title: "Reviewer", project_id: thread.project_id,
    lifecycle: { parent_thread_id: thread.id, relation: "subagent" },
  });
  function workers() {
    const navigate = vi.spyOn(routeModule, "navigate").mockImplementation(() => undefined);
    const read = vi.spyOn(familyApi, "readFamily");
    const subagents = ["a", "b"].map((id) => ({
      id, parentToolCallId: "call-" + id, agentThreadId: id, agentPath: "Reviewer", tool: "Task", status: "running",
    }));
    useThreadLogs.setState({ logs: { [thread.id]: { ...emptyLog, subagents } } });
    const active_run = { id: "run", thread_id: thread.id, state: "running" as const, error: null, started_at: "", ended_at: null };
    render(<BackgroundWorkLine thread={{ ...thread, active_run }} />);
    fireEvent.click(screen.getByRole("button", { name: "2 subagents" }));
    const buttons = screen.getAllByRole("button", { name: /Reviewer/ });
    return { navigate, read, buttons, subagents };
  }

  it("checks the selected sibling against the parent family and ignores an earlier reply", async () => {
    const { navigate, read, buttons } = workers();
    const family = { thread_id: thread.id, root_thread_id: thread.id, threads: [thread, child("b"), child("a")] };
    let resolve!: (answer: typeof family) => void;
    read.mockReturnValueOnce(new Promise((done) => { resolve = done; })).mockResolvedValueOnce(family);
    fireEvent.click(buttons[0]!);
    fireEvent.click(buttons[1]!);
    await waitFor(() => expect(navigate).toHaveBeenCalledWith({ name: "thread", id: "b" }));
    expect(read).toHaveBeenCalledTimes(2);
    await act(async () => resolve(family));
    expect(navigate).toHaveBeenCalledTimes(1);
  });

  it.each(["unrelated", "removed", "missing", "forbidden", "another project", "changed call"])(
    "opens Activity instead of an unverified worker (%s)", async (reason) => {
      const { navigate, read, buttons, subagents } = workers();
      const selected = child("b");
      if (reason === "unrelated") selected.lifecycle!.parent_thread_id = "a";
      if (reason === "removed") selected.project_removed = true;
      if (reason === "another project") selected.project_id = "other";
      if (reason === "forbidden") read.mockRejectedValue(new Error("denied"));
      else read.mockResolvedValue({
        thread_id: thread.id, root_thread_id: thread.id,
        threads: reason === "missing" ? [thread, child("a")] : [thread, child("a"), selected],
      });
      fireEvent.click(buttons[1]!);
      if (reason === "changed call") {
        const changed = subagents.map((agent) => ({ ...agent, parentToolCallId: "replacement" }));
        act(() => useThreadLogs.setState({ logs: { [thread.id]: { ...emptyLog, subagents: changed } } }));
      }
      await waitFor(() => expect(useUi.getState().panelTab).toBe("activity"));
      expect(navigate).not.toHaveBeenCalled();
    },
  );

  it("wires live thread state and dispatches clicks to bot inspector, terminal panel, and PR detail", () => {
    const onSelectBot = vi.fn();
    const navSpy = vi.spyOn(routeModule, "navigate").mockImplementation(() => undefined);

    const bot: DelegatedBotSummary = {
      thread_id: thread.id,
      bot_id: "bot-builder",
      bot_name: "Builder",
      role: "builder",
      face_shape: "circle",
      face_color: "#3b82f6",
      state: "executing",
      status_label: "Building",
      queue_depth: 0,
    };

    const pull: PullRequest = {
      number: 77,
      title: "Inline strip",
      url: "https://github.com/orbyn/app/pull/77",
      state: "open",
      draft: false,
      head: "feat/inline",
      base: "main",
      author: null,
      updated_at: null,
      labels: [],
      review_state: null,
      checks_state: "pass",
      checks: { total: 2, passing: 2, failing: 0, running: 0, failing_names: [] },
    };

    useThreadLogs.setState({
      logs: {
        [thread.id]: {
          ...emptyLog,
          backgroundTasks: {
            "sh-1": {
              taskId: "sh-1",
              kind: "shell",
              command: "vitest --watch",
              startedAt: "2026-01-01T00:00:00Z",
              state: "running",
              stoppable: true,
            },
          },
        },
      },
    });
    useThreadPulls.setState({
      byThread: {
        [thread.id]: {
          pulls: [pull],
          rows: [{ pull, repo: PRIMARY_REPO }],
          watched: [77],
          watchedByRepo: { [repoKey(PRIMARY_REPO)]: [77] },
          mergeable: {},
          loadedAt: Date.now(),
          busy: false,
          failed: false,
          failedRepos: [],
          repos: null,
        },
      },
    });

    // Sanity check pure model matches rendered pill text
    expect(
      buildBackgroundWorkSummary({
        bots: [bot],
        backgroundTasks: useThreadLogs.getState().logs[thread.id]?.backgroundTasks,
        pullRows: [{ pull, repo: PRIMARY_REPO }],
        watchedByRepo: { [repoKey(PRIMARY_REPO)]: [77] },
      })?.summaryText,
    ).toBe("1 subagent · 1 command · 1 PR");

    render(<BackgroundWorkLine thread={thread} bots={[bot]} onSelectBot={onSelectBot} />);

    fireEvent.click(screen.getByRole("button", { name: "1 subagent · 1 command · 1 PR" }));

    fireEvent.click(screen.getByRole("button", { name: /Builder/i }));
    expect(onSelectBot).toHaveBeenCalledWith("bot-builder");

    fireEvent.click(screen.getByRole("button", { name: /vitest --watch/i }));
    expect(useUi.getState().panelOpen).toBe(true);
    expect(useUi.getState().panelTab).toBe("terminal");

    fireEvent.click(screen.getByRole("button", { name: /#77 Inline strip/i }));
    expect(navSpy).toHaveBeenCalledWith({
      name: "pulls",
      project: "proj-1",
      number: 77,
    });
  });

  it("surfaces local dev servers from listThreadServers and opens them in browser on click", async () => {
    vi.spyOn(threadApi, "listThreadServers").mockResolvedValue([
      { port: 5173, pid: 1234, process: "vite", in_checkout: true },
    ]);
    const showInBrowser = vi.spyOn(useUi.getState(), "showInBrowser").mockImplementation(() => undefined);

    // Unsettled subagent should not show while thread.active_run is null
    useThreadLogs.setState({
      logs: {
        [thread.id]: {
          ...emptyLog,
          subagents: [{ id: "ghost", tool: "Task", status: "running", agentPath: "agents/Ghost" }],
        },
      },
    });

    render(<BackgroundWorkLine thread={thread} />);

    const toggle = await screen.findByRole("button", { name: "1 command" });
    fireEvent.click(toggle);

    const serverBtn = screen.getByRole("button", { name: /localhost:5173/i });
    fireEvent.click(serverBtn);
    expect(showInBrowser).toHaveBeenCalledWith("http://localhost:5173");
  });
});
