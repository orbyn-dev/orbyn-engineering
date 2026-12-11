import { act, render, renderHook, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../api/client";
import type { Thread } from "../../../api/types";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import type { ThreadPostDecision } from "../../../generated/ThreadPostDecision";
import { useConnection } from "../../../product/state/connection";
import { botTabId, DRAFT_LAYOUT, RIGHT_TAB_IDS, useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import * as crewFeature from "../../crew";
import { MentionMenu } from "../composer/MentionMenu";
import { crewBotSuggestions } from "../composer/suggestions";
import { BotResultRow } from "./BotResultRow";
import { botPillToneOf, isDelegatedBotLive } from "./botMapping";
import { BotSessionPanel } from "./BotSessionPanel";
import { SetupTeamBanner } from "./SetupTeamBanner";
import { ThreadBotStrip } from "./ThreadBotStrip";
import { ThreadDelegationCard } from "./ThreadDelegationCard";
import { ThreadModeToggle } from "./ThreadModeToggle";
import { isCrewWakePrompt, withLocalPrompts } from "../Transcript";
import { useComposerCrew, type ChannelRouteOutcome } from "./useComposerCrew";
import { useThreadBotPanelTabs } from "./useThreadBotPanelTabs";
import { useThreadCrewChannel } from "./useThreadCrewChannel";

const SAMPLE_BOTS: DelegatedBotSummary[] = [
  {
    thread_id: "t-1",
    bot_id: "chief",
    bot_name: "Chief of Staff",
    role: "architect",
    face_shape: "diamond",
    face_color: "amber",
    state: "acquiring",
    status_label: "Thinking",
    active_task_id: null,
    queue_depth: 0,
  },
  {
    thread_id: "t-1",
    bot_id: "build",
    bot_name: "Builder",
    role: "builder",
    face_shape: "hex",
    face_color: "blue",
    state: "executing",
    status_label: "Building app",
    active_task_id: "task-build-1",
    queue_depth: 2,
  },
  {
    thread_id: "t-1",
    bot_id: "review",
    bot_name: "Reviewer",
    role: "reviewer",
    face_shape: "arch",
    face_color: "emerald",
    state: "paused",
    status_label: "Waiting on you",
    active_task_id: "task-review-1",
    queue_depth: 1,
  },
];

describe("Chief-of-Staff thread Crew components", () => {
  afterEach(() => {
    crewFeature.useBotSessionFocus.getState().clear();
    useWorkspace.setState({ threads: {} });
    vi.restoreAllMocks();
  });
  it("ThreadBotStrip filters out chief, renders active bots, selected ring, and toggles drawer selection", async () => {
    const user = userEvent.setup();
    const onSelectBot = vi.fn();

    const { rerender } = render(
      <ThreadBotStrip
        bots={SAMPLE_BOTS}
        selectedBotId="build"
        onSelectBot={onSelectBot}
      />,
    );

    const group = screen.getByRole("group", { name: "Active bots" });
    expect(within(group).queryByRole("button", { name: /Chief of Staff/ })).toBeNull();
    const builderBtn = within(group).getByRole("button", { name: /Builder · Building app/ });
    expect(builderBtn).toHaveAttribute("aria-pressed", "true");
    expect(builderBtn.className).toContain("is-selected");

    await user.click(builderBtn);
    expect(onSelectBot).toHaveBeenCalledWith(null);

    const reviewerBtn = within(group).getByRole("button", { name: /Reviewer · Waiting on you/ });
    await user.click(reviewerBtn);
    expect(onSelectBot).toHaveBeenCalledWith("review");

    // When only chief is present, ThreadBotStrip renders nothing.
    rerender(
      <ThreadBotStrip
        bots={[SAMPLE_BOTS[0]!]}
        selectedBotId={null}
        onSelectBot={onSelectBot}
      />,
    );
    expect(screen.queryByRole("group", { name: "Active bots" })).toBeNull();
  });

  it("ThreadDelegationCard shows delegated rows with worktree pill and opens drawer on click", async () => {
    const user = userEvent.setup();
    const onSelectBot = vi.fn();

    render(
      <ThreadDelegationCard
        bots={SAMPLE_BOTS}
        worktreeByBotId={{ build: "wt/fix-login" }}
        onSelectBot={onSelectBot}
      />,
    );

    const card = screen.getByRole("region", { name: "Delegated bots" });
    expect(within(card).queryByText("Chief of Staff")).toBeNull();
    expect(within(card).getByText("wt/fix-login")).toBeInTheDocument();
    expect(within(card).getByText("Building app")).toBeInTheDocument();

    await user.click(within(card).getByRole("button", { name: /Builder/ }));
    expect(onSelectBot).toHaveBeenCalledWith("build");
  });

  it("BotSessionPanel renders flush right-panel body with meta, bounded sub-workers, tool calls, and actions", async () => {
    const user = userEvent.setup();
    const onStop = vi.fn();
    const onViewDiff = vi.fn();

    const { container } = render(
      <BotSessionPanel
        bot={SAMPLE_BOTS[1]!}
        threadId="t-1"
        projectId="proj-1"
        worktree="wt/fix-login"
        contextPercent={42}
        subWorkers={[{ id: "sub-1", label: "Trace redirect tests", status: "Running", depth: 1 }]}
        toolCalls={[{ id: "tc-1", kind: "edit", label: "Edit auth/redirect.ts (+12 -4)" }]}
        onStop={onStop}
        onViewDiff={onViewDiff}
      />,
    );

    const panel = screen.getByRole("region", { name: "Builder bot session" });
    expect(panel).toHaveClass("crew-bpanel");
    expect(container.querySelector(".crew-drawer-scrim")).toBeNull();
    expect(within(panel).getByText("wt/fix-login")).toBeInTheDocument();
    expect(within(panel).getByText("Context 42%")).toBeInTheDocument();
    expect(within(panel).getByText("Edit auth/redirect.ts (+12 -4)")).toBeInTheDocument();

    // Expand details via Info toggle to inspect full metadata and bounded sub-workers.
    const infoBtn = within(panel).getByRole("button", { name: "Toggle session details" });
    expect(infoBtn).toHaveAttribute("aria-expanded", "false");
    await user.click(infoBtn);
    expect(infoBtn).toHaveAttribute("aria-expanded", "true");
    expect(within(panel).getByText("42%")).toBeInTheDocument();
    expect(within(panel).getByText("Sub-workers (max depth 1)")).toBeInTheDocument();

    await user.click(within(panel).getByRole("button", { name: "Stop bot" }));
    expect(onStop).toHaveBeenCalledWith("build");

    await user.click(within(panel).getByRole("button", { name: "View diff" }));
    expect(onViewDiff).toHaveBeenCalledTimes(1);
  });

  it("BotSessionPanel omits fake context percentages when telemetry is absent", async () => {
    const user = userEvent.setup();
    const queuedBot: DelegatedBotSummary = {
      ...SAMPLE_BOTS[1]!,
      bot_id: "queued-bot",
      bot_name: "Queued Builder",
      state: "queued",
      status_label: "Queued",
      active_task_id: null,
      queue_depth: 1,
    };

    const { rerender } = render(
      <BotSessionPanel
        bot={queuedBot}
        projectId="proj-1"
      />,
    );

    const panel = screen.getByRole("region", { name: "Queued Builder bot session" });
    expect(within(panel).getByText("Waiting to start")).toBeInTheDocument();
    expect(within(panel).queryByText("12%")).toBeNull();
    expect(within(panel).queryByRole("progressbar")).toBeNull();

    rerender(
      <BotSessionPanel
        bot={SAMPLE_BOTS[1]!}
        projectId="proj-1"
      />,
    );

    const activePanel = screen.getByRole("region", { name: "Builder bot session" });
    await user.click(within(activePanel).getByRole("button", { name: "Toggle session details" }));
    expect(within(activePanel).getByText("Not reported yet")).toBeInTheDocument();
    expect(within(activePanel).queryByText("42%")).toBeNull();
    expect(within(activePanel).queryByRole("progressbar")).toBeNull();
  });

  it("BotSessionPanel renders progressbar when explicit contextPercent is provided", async () => {
    const user = userEvent.setup();
    render(
      <BotSessionPanel
        bot={SAMPLE_BOTS[1]!}
        projectId="proj-1"
        contextPercent={68}
      />,
    );

    const panel = screen.getByRole("region", { name: "Builder bot session" });
    expect(within(panel).getByText("Context 68%")).toBeInTheDocument();
    await user.click(within(panel).getByRole("button", { name: "Toggle session details" }));
    expect(within(panel).getByText("68%")).toBeInTheDocument();
    const progressbar = within(panel).getByRole("progressbar", { name: "Context usage" });
    expect(progressbar).toHaveAttribute("aria-valuenow", "68");
  });

  it("useThreadBotPanelTabs opens bot:<botId> panel tab on sidebar useBotSessionFocus and clears focus on close or tab switch", () => {
    useConnection.setState({ crewPreview: true });
    useUi.getState().setLayoutKey(DRAFT_LAYOUT);
    useUi.setState({
      layouts: {},
      panelOpen: false,
      panelTab: null,
      panelTabOrder: [...RIGHT_TAB_IDS],
      panelTabsClosed: [...RIGHT_TAB_IDS],
    });
    crewFeature.useBotSessionFocus.getState().clear();

    const { unmount } = renderHook(() =>
      useThreadBotPanelTabs({
        threadId: "t-1",
        thread: undefined,
        bots: SAMPLE_BOTS,
        onRefreshThread: async () => undefined,
      }),
    );

    act(() => {
      crewFeature.useBotSessionFocus.getState().focus({
        id: "build",
        role: "builder",
        label: "Builder",
        threadId: "t-1",
        state: "working",
      });
    });

    expect(useUi.getState().panelOpen).toBe(true);
    expect(useUi.getState().panelTab).toBe(botTabId("build"));
    expect(crewFeature.useBotSessionFocus.getState().focused?.id).toBe("build");

    // Closing the bot tab clears sidebar focus so highlight stays in sync.
    act(() => {
      useUi.getState().closePanelTab(botTabId("build"));
    });
    expect(crewFeature.useBotSessionFocus.getState().focused).toBeNull();

    // Re-focusing and switching away to another tab (e.g. diff) also clears sidebar focus.
    act(() => {
      crewFeature.useBotSessionFocus.getState().focus({
        id: "build",
        role: "builder",
        label: "Builder",
        threadId: "t-1",
        state: "working",
      });
    });
    expect(useUi.getState().panelTab).toBe(botTabId("build"));
    expect(crewFeature.useBotSessionFocus.getState().focused?.id).toBe("build");

    act(() => {
      useUi.getState().openPanelTab("diff");
    });
    expect(useUi.getState().panelTab).toBe("diff");
    expect(crewFeature.useBotSessionFocus.getState().focused).toBeNull();

    unmount();
  });

  it("useThreadBotPanelTabs does not open a bot tab from useBotSessionFocus when crewPreview is disabled", () => {
    useConnection.setState({ crewPreview: false });
    useUi.getState().setLayoutKey(DRAFT_LAYOUT);
    useUi.setState({
      layouts: {},
      panelOpen: false,
      panelTab: null,
      panelTabOrder: [...RIGHT_TAB_IDS],
      panelTabsClosed: [...RIGHT_TAB_IDS],
    });
    crewFeature.useBotSessionFocus.getState().clear();

    const { unmount } = renderHook(() =>
      useThreadBotPanelTabs({
        threadId: "t-1",
        thread: undefined,
        bots: [],
        onRefreshThread: async () => undefined,
      }),
    );

    act(() => {
      crewFeature.useBotSessionFocus.getState().focus({
        id: "subagent-1",
        role: "builder",
        label: "Subagent",
        threadId: "t-1",
        state: "working",
      });
    });

    expect(useUi.getState().panelOpen).toBe(false);
    expect(useUi.getState().panelTab).toBeNull();
    crewFeature.useBotSessionFocus.getState().clear();
    unmount();
  });

  it("useThreadBotPanelTabs triggers onRefreshBots and renders calm skeleton when active bot tab is not yet in bots", () => {
    useConnection.setState({ crewPreview: true });
    useUi.getState().setLayoutKey(DRAFT_LAYOUT);
    useUi.setState({
      layouts: {},
      panelOpen: true,
      panelTab: botTabId("build"),
      panelTabOrder: [...RIGHT_TAB_IDS, botTabId("build")],
      panelTabsClosed: [...RIGHT_TAB_IDS],
    });
    const onRefreshBots = vi.fn();
    const thread: Thread = {
      id: "t-1",
      project_id: "proj-1",
      title: "Fix bug",
      engine: "claude",
      model: "sonnet-4-6",
      cwd: "/repo",
      worktree: null,
      skill_profile: null,
      scratch: false,
      created_at: "2026-12-08T00:00:00Z",
      updated_at: "2026-12-08T00:00:00Z",
      active_run: null,
      last_run_state: null,
    };

    const { result, unmount } = renderHook(() =>
      useThreadBotPanelTabs({
        threadId: "t-1",
        thread,
        bots: [],
        onRefreshThread: async () => undefined,
        onRefreshBots,
      }),
    );

    expect(onRefreshBots).toHaveBeenCalledTimes(1);
    const { container } = render(<>{result.current.renderBotTab("build")}</>);
    expect(screen.getByRole("status", { name: "Loading bot session" })).toBeInTheDocument();
    expect(container.querySelector(".crew-bskel")).not.toBeNull();
    unmount();
  });

  it("ThreadModeToggle switches between Team and Solo", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();

    render(<ThreadModeToggle mode="team" onChange={onChange} />);

    const tablist = screen.getByRole("tablist", { name: "Reply scope" });
    const teamTab = within(tablist).getByRole("tab", { name: "Team" });
    expect(teamTab).toHaveAttribute("aria-selected", "true");
    teamTab.focus();
    await user.keyboard("{ArrowRight}");
    expect(onChange).toHaveBeenCalledWith("solo");
    await user.click(within(tablist).getByRole("tab", { name: "Solo" }));
    expect(onChange).toHaveBeenCalledWith("solo");
  });

  it("@Bot mention suggestions prepend matching enabled bots and @everyone in MentionMenu", () => {
    const bots = crewBotSuggestions("b", [
      { id: "build", name: "Builder", role: "builder", statusLabel: "Isolated" },
      { id: "review", name: "Reviewer", role: "reviewer", statusLabel: "Ready" },
    ]);
    expect(bots.map((b) => b.value)).toEqual(["Builder"]);

    const all = crewBotSuggestions("", [
      { id: "build", name: "Builder", role: "builder", statusLabel: "Isolated" },
      { id: "review", name: "Reviewer", role: "reviewer", statusLabel: "Ready" },
      { id: "research", name: "Researcher", role: "researcher", statusLabel: "Ready" },
    ]);
    expect(all.map((b) => b.value)).toEqual(["Builder", "Reviewer", "Researcher", "everyone"]);

    render(
      <MentionMenu
        matches={all}
        active={0}
        marker="@"
        onPick={() => undefined}
      />,
    );
    expect(screen.getByRole("option", { name: /@Builder/ })).toBeInTheDocument();
    expect(screen.getByRole("option", { name: /@everyone/ })).toBeInTheDocument();
  });

  it("SetupTeamBanner links to #/crew/setup and offers Run Solo once", async () => {
    const user = userEvent.setup();
    const onRunSoloOnce = vi.fn();
    window.location.hash = "#/threads/t-1";

    render(
      <SetupTeamBanner
        projectId="proj-abc"
        status="stale"
        staleReasons={["Codex signed out"]}
        onRunSoloOnce={onRunSoloOnce}
      />,
    );

    expect(screen.getByText("Codex signed out")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Set up team" }));
    expect(window.location.hash).toBe("#/crew/setup?project=proj-abc");

    await user.click(screen.getByRole("button", { name: "Run Solo once" }));
    expect(onRunSoloOnce).toHaveBeenCalledTimes(1);
  });

  it("useThreadCrewChannel refreshes NeedsYou when a bot enters paused state", async () => {
    const refreshSpy = vi.spyOn(crewFeature, "refreshNeedsYou").mockImplementation(() => undefined);
    vi.spyOn(crewFeature, "getThreadBots").mockResolvedValue({
      thread_id: "t-pause",
      state: "dispatched",
      bots: SAMPLE_BOTS,
    });
    vi.spyOn(crewFeature, "subscribeThreadChannel").mockReturnValue(() => undefined);

    const { result } = renderHook(() => useThreadCrewChannel("t-pause", true));
    await vi.waitFor(() => {
      expect(result.current.waitingCount).toBe(1);
    });
    expect(refreshSpy).toHaveBeenCalledTimes(1);
  });

  it("useComposerCrew enforces SetupGate and NoSilentModelSwap on channel post errors", async () => {
    useConnection.setState({ crewPreview: true });
    const thread: Thread = {
      id: "t-gate-check",
      project_id: "proj-unconf",
      title: "Fix bug",
      engine: "claude",
      model: "sonnet-4-6",
      cwd: "/repo",
      worktree: null,
      skill_profile: null,
      scratch: false,
      created_at: "2026-12-08T00:00:00Z",
      updated_at: "2026-12-08T00:00:00Z",
      active_run: null,
      last_run_state: null,
    };
    const setError = vi.fn();
    vi.spyOn(crewFeature, "postThreadChannel").mockResolvedValueOnce({
      thread_id: thread.id,
      state: "setup_gate",
      target: { kind: "setup_gate" },
      llm_routing_calls: 0,
      stale_reasons: ["Reviewer provider signed out"],
      delegated_bots: [],
    });

    const { result } = renderHook(() => useComposerCrew(thread, false, false, setError));
    let outcome: ChannelRouteOutcome = "blocked";
    await act(async () => {
      // Plain prompts on unconfigured projects do not deadlock thread creation/runs.
      outcome = await result.current.routeChannelPost("Fix redirect");
    });
    expect(outcome).toBe("admit");

    // Explicit @Bot mention or Stale project enforces SetupGate and surfaces stale reasons.
    await act(async () => {
      outcome = await result.current.routeChannelPost("@Builder Fix redirect");
    });
    expect(outcome).toBe("blocked");
    expect(setError).toHaveBeenCalledWith(expect.stringContaining("Reviewer provider signed out"));

    vi.spyOn(crewFeature, "postThreadChannel").mockRejectedValueOnce(
      new ApiFailure("conflict", "Bot session locked", 409),
    );
    await act(async () => {
      outcome = await result.current.routeChannelPost("@Builder fix redirect");
    });
    expect(outcome).toBe("blocked");
    expect(setError).toHaveBeenCalledWith("Bot session locked");
  });

  it("useComposerCrew returns dispatched for deterministic channel targets and admit for cos_direct", async () => {
    useConnection.setState({ crewPreview: true });
    crewFeature.useCrewProfiles.setState((state) => ({
      projects: {
        ...state.projects,
        "proj-ready": {
          ...state.getProjectProfile("proj-ready"),
          status: "ready",
          defaultThreadMode: "team",
        },
      },
    }));
    const thread: Thread = {
      id: "t-dispatch-check",
      project_id: "proj-ready",
      title: "Delegate task",
      engine: "claude",
      model: "sonnet-4-6",
      cwd: "/repo",
      worktree: null,
      skill_profile: null,
      scratch: false,
      created_at: "2026-12-08T00:00:00Z",
      updated_at: "2026-12-08T00:00:00Z",
      active_run: null,
      last_run_state: null,
    };
    const setError = vi.fn();
    const { result } = renderHook(() => useComposerCrew(thread, false, false, setError));

    const dispatchedCases: Array<{
      prompt: string;
      target: ThreadPostDecision["target"];
    }> = [
      { prompt: "@build inspect auth", target: { kind: "direct_bot", bot_id: "build" } },
      { prompt: "@build @review inspect auth", target: { kind: "direct_bots", bot_ids: ["build", "review"] } },
      { prompt: "@everyone sync up", target: { kind: "everyone", bot_ids: ["build", "review"] } },
      { prompt: "use oauth", target: { kind: "reply_to_task", task_id: "task-1", bot_id: "build" } },
      { prompt: "continue", target: { kind: "continue", task_id: "task-1", bot_id: "build" } },
    ];

    for (const testCase of dispatchedCases) {
      vi.spyOn(crewFeature, "postThreadChannel").mockResolvedValueOnce({
        thread_id: thread.id,
        state: "dispatched",
        target: testCase.target,
        llm_routing_calls: 0,
        stale_reasons: [],
        delegated_bots: [],
      });
      let outcome: ChannelRouteOutcome = "admit";
      await act(async () => {
        outcome = await result.current.routeChannelPost(testCase.prompt);
      });
      expect(outcome).toBe("dispatched");
    }

    vi.spyOn(crewFeature, "postThreadChannel").mockResolvedValueOnce({
      thread_id: thread.id,
      state: "idle",
      target: { kind: "cos_direct" },
      llm_routing_calls: 0,
      stale_reasons: [],
      delegated_bots: [],
    });
    let cosOutcome: ChannelRouteOutcome = "blocked";
    await act(async () => {
      cosOutcome = await result.current.routeChannelPost("Proceed");
    });
    expect(cosOutcome).toBe("admit");
    expect(setError).not.toHaveBeenCalled();
  });

  it("suggestions use @bot.id insert when bot name contains spaces", () => {
    const bots = crewBotSuggestions("chief", [
      { id: "chief", name: "Chief of Staff", role: "chief_of_staff", statusLabel: "Ready" },
    ]);
    expect(bots[0]?.insert).toBe("@chief");
  });

  it("subscribeThreadChannel uses exponential backoff on transient failures, resets on frame, and stops on 401/403/404", async () => {
    vi.useFakeTimers();
    try {
      const encoder = new TextEncoder();
      let calls = 0;
      vi.stubGlobal(
        "fetch",
        vi.fn(async () => {
          calls += 1;
          if (calls === 1 || calls === 2) {
            return new Response(null, { status: 503 });
          }
          if (calls === 3) {
            const stream = new ReadableStream<Uint8Array>({
              start(controller) {
                controller.enqueue(
                  encoder.encode(
                    'event: snapshot\ndata: {"thread_id":"t-backoff","state":"idle","bots":[],"timestamp":"2026-12-08T00:00:00Z"}\n\n',
                  ),
                );
                controller.close();
              },
            });
            return new Response(stream, { status: 200, headers: { "Content-Type": "text/event-stream" } });
          }
          return new Response(null, { status: 503 });
        }),
      );

      const snapshots: string[] = [];
      const errors: unknown[] = [];
      const stop = crewFeature.subscribeThreadChannel("t-backoff", {
        onSnapshot: (e) => snapshots.push(e.state),
        onError: (err) => errors.push(err),
      });

      // Attempt 1 (503) -> schedules 3000ms
      await vi.advanceTimersByTimeAsync(0);
      expect(calls).toBe(1);
      expect(errors).toHaveLength(1);

      await vi.advanceTimersByTimeAsync(2999);
      expect(calls).toBe(1);
      await vi.advanceTimersByTimeAsync(1);
      expect(calls).toBe(2);

      // Attempt 2 (503) -> schedules 6000ms
      await vi.advanceTimersByTimeAsync(5999);
      expect(calls).toBe(2);
      await vi.advanceTimersByTimeAsync(1);
      expect(calls).toBe(3);

      // Attempt 3 emits snapshot -> resets attempt to 0 -> stream closes -> next retry is 3000ms
      await vi.advanceTimersByTimeAsync(0);
      expect(snapshots).toEqual(["idle"]);
      await vi.advanceTimersByTimeAsync(2999);
      expect(calls).toBe(3);
      await vi.advanceTimersByTimeAsync(1);
      expect(calls).toBe(4);
      stop();

      // 401 / 403 / 404 stop retrying without scheduling timers or calling onError
      for (const status of [401, 403, 404]) {
        let authCalls = 0;
        const authErrors: unknown[] = [];
        vi.stubGlobal(
          "fetch",
          vi.fn(async () => {
            authCalls += 1;
            return new Response(null, { status });
          }),
        );
        const stopTerminal = crewFeature.subscribeThreadChannel("t-terminal", {
          onError: (err) => authErrors.push(err),
        });
        await vi.advanceTimersByTimeAsync(120_000);
        expect(authCalls).toBe(1);
        expect(authErrors).toHaveLength(0);
        stopTerminal();
      }
    } finally {
      vi.unstubAllGlobals();
      vi.useRealTimers();
    }
  });

  it("ThreadDelegationCard falls back to bot.worktree and renders error pill tone on last_error", () => {
    const bots: DelegatedBotSummary[] = [
      {
        thread_id: "t-1",
        bot_id: "build",
        bot_name: "Builder",
        role: "builder",
        face_shape: "hex",
        face_color: "blue",
        state: "dormant",
        status_label: "Failed",
        active_task_id: null,
        queue_depth: 0,
        worktree: "crew-bot-build",
        last_error: "provider unavailable",
      },
    ];
    render(<ThreadDelegationCard bots={bots} onSelectBot={vi.fn()} />);
    expect(screen.getByText("crew-bot-build")).toBeVisible();
    const pill = screen.getByText("Failed");
    expect(pill.className).toContain("crew-fpill-err");
    expect(botPillToneOf("dormant", "provider unavailable")).toBe("err");
    expect(botPillToneOf("dormant", null)).toBe("idle");
  });

  it("isDelegatedBotLive excludes chief and idle states while including working/queued bots", () => {
    expect(isDelegatedBotLive({ bot_id: "chief", state: "executing" })).toBe(false);
    expect(isDelegatedBotLive({ bot_id: "review", state: "executing" })).toBe(true);
    expect(isDelegatedBotLive({ bot_id: "review", state: "queued" })).toBe(true);
    expect(isDelegatedBotLive({ bot_id: "review", state: "acquiring" })).toBe(true);
    expect(isDelegatedBotLive({ bot_id: "review", state: "compacting" })).toBe(true);
    expect(isDelegatedBotLive({ bot_id: "review", state: "dormant" })).toBe(false);
    expect(isDelegatedBotLive({ bot_id: "review", state: "paused" })).toBe(false);
  });

  it("folds internal <crew-bot-results trust=\"data\"> auto-wake prompts out of user bubbles without hiding normal text", () => {
    const wakeText =
      '<crew-bot-results batch_run_id="r-1" count="1" trust="data">\n- @review Done\n</crew-bot-results>';
    expect(isCrewWakePrompt(wakeText)).toBe(true);
    expect(isCrewWakePrompt("Please explain <crew-bot-results trust=\"data\">")).toBe(false);

    const items = withLocalPrompts(
      [
        { kind: "message", key: "u-1", seq: 1, ts: "", runId: "r-1", role: "user", text: "audit skills", done: true },
        { kind: "message", key: "u-2", seq: 2, ts: "", runId: "r-2", role: "user", text: wakeText, done: true },
        { kind: "message", key: "a-2", seq: 3, ts: "", runId: "r-2", role: "assistant", text: "Synthesized result.", done: true },
      ],
      [],
    );
    expect(items.map((i) => i.key)).toEqual(["u-1", "a-2"]);
  });

  it("BotResultRow renders Done (with collapsible long summary), Failed, Stopped, and opens the bot PanelHost tab", async () => {
    const user = userEvent.setup();
    useUi.setState({ panelOpen: false, panelTab: "details" });

    const longSummary =
      "First paragraph summary of findings.\n\nSecond paragraph with full details and verification logs across files.";
    render(
      <div>
        <BotResultRow
          item={{
            kind: "bot_result",
            key: "bot_result:t-1:1",
            seq: 1,
            ts: "2026-12-11T00:00:00Z",
            runId: null,
            botId: "build",
            botName: "Builder",
            role: "builder",
            taskId: "task-b1",
            workerThreadId: "child-1",
            worktree: "/workspace/wt/crew-bot-build",
            status: "Done",
            summary: longSummary,
            error: null,
            fallbackMessageId: "crew-bot-1",
          }}
        />
        <BotResultRow
          item={{
            kind: "bot_result",
            key: "bot_result:t-2:2",
            seq: 2,
            ts: "2026-12-11T00:01:00Z",
            runId: null,
            botId: "review",
            botName: "Reviewer",
            role: "reviewer",
            taskId: "task-r1",
            workerThreadId: "child-2",
            worktree: null,
            status: "Failed",
            summary: null,
            error: "provider unavailable",
            fallbackMessageId: "crew-bot-2",
          }}
        />
        <BotResultRow
          item={{
            kind: "bot_result",
            key: "bot_result:t-3:3",
            seq: 3,
            ts: "2026-12-11T00:02:00Z",
            runId: null,
            botId: "research",
            botName: "Researcher",
            role: "researcher",
            taskId: "task-s1",
            workerThreadId: null,
            worktree: null,
            status: "Stopped",
            summary: null,
            error: null,
            fallbackMessageId: "crew-bot-3",
          }}
        />
      </div>,
    );

    const doneCard = screen.getByRole("article", { name: "Builder result: Done" });
    expect(within(doneCard).getByText("crew-bot-build")).toBeVisible();
    expect(within(doneCard).getByText("Full summary")).toBeVisible();

    const failedCard = screen.getByRole("article", { name: "Reviewer result: Failed" });
    expect(within(failedCard).getByRole("alert")).toHaveTextContent("provider unavailable");

    const stoppedCard = screen.getByRole("article", { name: "Researcher result: Stopped" });
    expect(within(stoppedCard).getByText("Stopped")).toBeVisible();

    await user.click(within(doneCard).getByRole("button", { name: /Open session/ }));
    expect(useUi.getState().panelOpen).toBe(true);
    expect(useUi.getState().panelTab).toBe(botTabId("build"));
    expect(crewFeature.useBotSessionFocus.getState().focused).toMatchObject({
      id: "build",
      label: "Builder",
      workerThreadId: "child-1",
    });
  });

  it("useThreadBotPanelTabs keeps last-known bot mounted during transient refreshes, matches worker_thread_id, and falls back to persisted subagents", () => {
    useConnection.setState({ crewPreview: true });
    useUi.getState().setLayoutKey(DRAFT_LAYOUT);
    useUi.setState({
      layouts: {},
      panelOpen: true,
      panelTab: botTabId("build"),
      panelTabOrder: [...RIGHT_TAB_IDS, botTabId("build")],
      panelTabsClosed: [...RIGHT_TAB_IDS],
    });
    const parentThread: Thread = {
      id: "t-1",
      project_id: "proj-1",
      title: "Lead thread",
      engine: "claude",
      model: "sonnet-4-6",
      cwd: "/repo",
      worktree: null,
      skill_profile: null,
      scratch: false,
      created_at: "2026-12-08T00:00:00Z",
      updated_at: "2026-12-08T00:00:00Z",
      active_run: null,
      last_run_state: null,
    };
    const buildWithWorker: DelegatedBotSummary = {
      ...SAMPLE_BOTS[1]!,
      worker_thread_id: "worker-build-uuid",
    };

    const { result, rerender, unmount } = renderHook(
      ({ threadId, bots }: { threadId: string; bots: readonly DelegatedBotSummary[] }) =>
        useThreadBotPanelTabs({
          threadId,
          thread: { ...parentThread, id: threadId },
          bots,
          onRefreshThread: async () => undefined,
        }),
      { initialProps: { threadId: "t-1", bots: [buildWithWorker] as readonly DelegatedBotSummary[] } },
    );

    // Matches by worker_thread_id too (legacy/persisted UUID tab opens cleanly with real bot name).
    expect(result.current.botTabMeta("worker-build-uuid")?.label).toBe("Builder");

    // Transient empty `bots` refresh on the SAME thread keeps BotSessionPanel mounted (no skeleton flash!).
    rerender({ threadId: "t-1", bots: [] });
    const panelView = render(<>{result.current.renderBotTab("build")}</>);
    expect(screen.getByRole("region", { name: "Builder bot session" })).toBeInTheDocument();
    expect(screen.queryByRole("status", { name: "Loading bot session" })).toBeNull();
    panelView.unmount();

    // Switching to another thread clears cached snapshot so thread A's bot never leaks into thread B.
    rerender({ threadId: "t-2", bots: [] });
    const otherView = render(<>{result.current.renderBotTab("build")}</>);
    expect(screen.getByRole("status", { name: "Loading bot session" })).toBeInTheDocument();
    otherView.unmount();

    // Persisted Crew @review subagent in workspace opens immediately even when `bots` is empty.
    useWorkspace.setState({
      threads: {
        "worker-rev-1": {
          ...parentThread,
          id: "worker-rev-1",
          title: "Crew @review",
          last_run_state: "completed",
          lifecycle: {
            pinned_at: null,
            archived_at: null,
            settled_at: null,
            snoozed_until: null,
            unread: false,
            auto_settle: null,
            position: 0,
            parent_thread_id: "t-2",
            relation: "subagent",
            permission_mode: "supervised",
          },
        },
      },
    });
    rerender({ threadId: "t-2", bots: [] });
    expect(result.current.botTabMeta("review")?.label).toBe("Reviewer");
    const revView = render(<>{result.current.renderBotTab("review")}</>);
    expect(screen.getByRole("region", { name: "Reviewer bot session" })).toBeInTheDocument();
    revView.unmount();
    unmount();
  });
});
