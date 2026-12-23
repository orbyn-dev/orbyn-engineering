import { readFileSync } from "node:fs";
import { join } from "node:path";
import { useState } from "react";
import { act, render, renderHook, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { EngineModels, EngineStatus, QueuedMessage, Run, Thread } from "../../../api/types";
import type { CrewPolicyRead } from "../../../generated/CrewPolicyRead";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import type { SessionPlan } from "../../../generated/SessionPlan";
import { runHandlers } from "../../../product/shell/shortcuts";
import { useModelStore } from "../../../product/state/modelStore";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { botAllStopKey, runPendingStop } from "../../crew";
import { Composer } from "../composer/Composer";
import { installComposerTransport } from "../composer/support/composerTransport";
import { useCrewStopQueue } from "../crew/continuity/useCrewStopQueue";
import { QueuedMessages } from "../messages/QueuedMessages";
import { MissionDock, shouldMissionDockOwnGoal } from "./MissionDock";

const claudeEngine: EngineStatus = {
  id: "claude",
  name: "Claude Code",
  installed: true,
  auth: "logged_in",
  tier: "managed",
  capabilities: {
    managed: true,
    approvals: true,
    permission_modes: ["supervised", "auto_edits", "auto", "full_access"],
    skill_delivery: [],
    streaming: true,
    resume: true,
    mcp: true,
    sandbox: true,
    goal_control: true,
    decline_feedback: true,
    steer: true,
  },
} as unknown as EngineStatus;

const kiroEngine: EngineStatus = {
  ...claudeEngine,
  id: "kiro",
  name: "Kiro",
  tier: "acp",
  capabilities: {
    ...claudeEngine.capabilities,
    managed: false,
    approvals: false,
    permission_modes: ["no_approvals"],
    goal_control: false,
  },
} as unknown as EngineStatus;

const claudeCatalog: EngineModels = {
  favorites: [],
  engine: "claude",
  source: "engine",
  checked_at: "fixture",
  error: null,
  fallback: false,
  models: [
    { id: "sonnet-4-6", label: "Sonnet 4.6", description: null, is_default: true, custom: false, options: [] },
    { id: "opus-4-6", label: "Opus 4.6", description: null, is_default: false, custom: false, options: [] },
  ],
  options: [],
  agents: [],
  output_styles: [],
};

const baseThread: Thread = {
  id: "t-studio",
  project_id: "p-atlas",
  title: "Fix sidebar parent thread identity",
  engine: "claude",
  model: "sonnet-4-6",
  cwd: "/workspace/atlas",
  worktree: { branch: "fix/sidebar-chief" },
  skill_profile: null,
  scratch: false,
  active_run: null,
  last_run_state: "completed",
  created_at: "2026-12-20T09:00:00Z",
  updated_at: "2026-12-20T09:10:00Z",
  lifecycle: { permission_mode: "supervised" },
} as unknown as Thread;

const samplePlan: SessionPlan = {
  id: "plan-studio",
  title: "Ship Mission Dock",
  markdown: "",
  constraints: "",
  steps: [
    { id: "s1", title: "Preserve Chief of Staff label", completed: true },
    { id: "s2", title: "Run sidebar Vitest suite", completed: true },
    { id: "s3", title: "Capture matched screenshots", completed: false, status: "in_progress" },
  ],
};

const sampleQueued: QueuedMessage = {
  id: "q-1",
  thread_id: "t-studio",
  prompt: "Draft concise PR summary",
  attachment_ids: [],
  held: false,
  created_at: "2026-12-20T09:08:00Z",
};

const liveBot: DelegatedBotSummary = {
  thread_id: "t-studio",
  bot_id: "qa",
  bot_name: "QA",
  role: "tester",
  face_shape: "circle",
  face_color: "cyan",
  state: "executing",
  status_label: "Capturing screenshots",
  active_task_id: "task-qa-1",
  queue_depth: 0,
};

const jsonResponse = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });

function stubPlanFetch(plan: SessionPlan | null, calls?: Array<{ method: string; url: string; body?: unknown }>) {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string, init?: RequestInit) => {
      const method = (init?.method ?? "GET").toUpperCase();
      const body = init?.body ? JSON.parse(String(init.body)) : undefined;
      calls?.push({ method, url: String(input), ...(body !== undefined ? { body } : {}) });
      if (/^\/api\/threads\/[^/]+\/session-plan$/.test(String(input))) {
        return jsonResponse({ revision: plan ? 1 : 0, plan });
      }
      if (/^\/api\/threads\/[^/]+$/.test(String(input))) {
        return jsonResponse(baseThread);
      }
      if (/^\/api\/threads\/[^/]+\/(queue|runs)$/.test(String(input))) {
        return jsonResponse({ id: "req-1" });
      }
      return jsonResponse({ code: "not_found", message: "Not found" }, 404);
    }),
  );
}

beforeEach(() => {
  useUi.setState({ drafts: {}, persistentComposerContext: false });
  useThreadLogs.setState({ logs: {}, streams: {}, prompts: {} });
  useModelStore.setState({ byEngine: { claude: claudeCatalog }, loading: {}, errors: {} });
  useWorkspace.setState({
    projects: {
      data: [{ id: "p-atlas", name: "Atlas", path: "/workspace/atlas", trusted: true, is_git: true, managed: true, scratch: false, created_at: "" }],
      error: null,
      loading: false,
    },
    threads: { [baseThread.id]: baseThread },
    engines: { data: [claudeEngine, kiroEngine], error: null, loading: false },
    approvals: { data: [], error: null, loading: false },
  });
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("MissionDock", () => {
  it("renders nothing with zero reserved space when idle with no to-dos, queued items, or active goal", async () => {
    stubPlanFetch(null);
    const { container } = render(
      <MissionDock thread={baseThread} engine={claudeEngine} bots={[]} queued={[]} />,
    );
    await waitFor(() => expect(container).toBeEmptyDOMElement());
  });

  it("renders collapsed by default with active goal, progress, queued badge, and expands to To-dos + Workflow actions + Queued messages", async () => {
    const user = userEvent.setup();
    const calls: Array<{ method: string; url: string; body?: unknown }> = [];
    stubPlanFetch(samplePlan, calls);
    const onStopRun = vi.fn();

    const activeThread: Thread = {
      ...baseThread,
      active_run: { id: "run-1", state: "running", started_at: new Date().toISOString() } as Run,
      goal: { objective: "Keep parent sidebar rows as Chief of Staff", status: "active" },
    } as Thread;

    render(
      <MissionDock
        thread={activeThread}
        engine={claudeEngine}
        bots={[]}
        goalObjective="Keep parent sidebar rows as Chief of Staff"
        queued={[sampleQueued]}
        onStopRun={onStopRun}
        queuedContent={
          <QueuedMessages
            threadId={activeThread.id}
            items={[sampleQueued]}
            running
            canSteer
            onChange={vi.fn()}
          />
        }
      />,
    );

    const dock = await screen.findByRole("region", { name: "Mission dock" });
    expect(dock).toHaveAttribute("data-mission-dock", "collapsed");
    expect(dock.querySelector(".spin")).not.toBeNull();
    expect(within(dock).getByText("Keep parent sidebar rows as Chief of Staff")).toBeVisible();
    expect(await within(dock).findByText("2/3 done")).toBeVisible();
    expect(within(dock).getByText("1 queued")).toBeVisible();

    const detailsBtn = within(dock).getByRole("button", { name: "Show mission details" });
    expect(detailsBtn).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByRole("region", { name: "To-dos" })).toBeNull();

    await user.click(detailsBtn);
    expect(dock).toHaveAttribute("data-mission-dock", "expanded");
    expect(detailsBtn).toHaveAttribute("aria-expanded", "true");
    expect(detailsBtn).toHaveAccessibleName("Hide mission details");

    const todos = within(dock).getByRole("region", { name: "To-dos" });
    expect(todos).toHaveTextContent("Capture matched screenshots");
    // WorkflowPlanActions stay outside section[aria-label="To-dos"] per workflows.test.tsx contract.
    expect(within(todos).queryByRole("button", { name: "Save as workflow" })).toBeNull();
    expect(within(dock).getByRole("button", { name: "Save as workflow" })).toBeVisible();
    expect(within(dock).getByRole("button", { name: "Workflows" })).toBeVisible();

    const queuedRegion = within(dock).getByRole("region", { name: "Queued messages" });
    expect(queuedRegion).toHaveTextContent("Draft concise PR summary");
    expect(within(queuedRegion).getByRole("button", { name: "Edit: Draft concise PR summary" })).toBeEnabled();

    await user.click(within(dock).getByRole("button", { name: "Pause goal" }));
    await waitFor(() =>
      expect(calls.some((call) => call.method === "POST" && call.url === "/api/threads/t-studio/queue")).toBe(true),
    );

    await user.click(within(dock).getByRole("button", { name: "Stop active run" }));
    expect(onStopRun).toHaveBeenCalledOnce();
  });

  it("owns goal deduplication for active non-hero threads and exposes Clear goal without duplicating GoalLine", async () => {
    const user = userEvent.setup();
    const calls: Array<{ method: string; url: string; body?: unknown }> = [];
    stubPlanFetch(null, calls);

    const goalThread: Thread = {
      ...baseThread,
      goal: { objective: "Polish Studio integrated layout", status: "active" },
    } as Thread;

    expect(shouldMissionDockOwnGoal({ record: false, hero: false, thread: goalThread })).toBe(true);
    expect(shouldMissionDockOwnGoal({ record: true, hero: false, thread: goalThread })).toBe(false);
    expect(shouldMissionDockOwnGoal({ record: false, hero: true, thread: goalThread })).toBe(false);
    expect(
      shouldMissionDockOwnGoal({
        record: false,
        hero: false,
        thread: { ...goalThread, lifecycle: { ...goalThread.lifecycle, archived_at: "2026-12-23T00:00:00Z" } } as Thread,
      }),
    ).toBe(false);
    expect(shouldMissionDockOwnGoal({ record: false, hero: false, thread: baseThread })).toBe(false);

    // Goal-only idle thread still renders MissionDock and exposes Clear goal directly in the action bar.
    const idleGoal = render(<MissionDock thread={goalThread} engine={claudeEngine} bots={[]} queued={[]} />);
    const dock = await screen.findByRole("region", { name: "Mission dock" });
    expect(within(dock).getByText("Polish Studio integrated layout")).toBeVisible();
    await user.click(within(dock).getByRole("button", { name: "Clear goal" }));
    await waitFor(() =>
      expect(
        calls.some(
          (call) =>
            call.method === "POST" &&
            call.url === "/api/threads/t-studio/runs" &&
            (call.body as { prompt?: string } | undefined)?.prompt === "/goal clear",
        ),
      ).toBe(true),
    );
    idleGoal.unmount();

    // When plan steps exist, Clear goal sits in the expanded Details panel outside section[aria-label="To-dos"].
    calls.length = 0;
    stubPlanFetch(samplePlan, calls);
    render(<MissionDock thread={goalThread} engine={claudeEngine} bots={[]} queued={[]} />);
    const dockWithPlan = await screen.findByRole("region", { name: "Mission dock" });
    await waitFor(() => expect(within(dockWithPlan).getByRole("button", { name: "Show mission details" })).toBeVisible());
    await user.click(within(dockWithPlan).getByRole("button", { name: "Show mission details" }));
    const todos = within(dockWithPlan).getByRole("region", { name: "To-dos" });
    expect(within(todos).queryByRole("button", { name: "Clear goal" })).toBeNull();
    await user.click(within(dockWithPlan).getByRole("button", { name: "Clear goal" }));
    await waitFor(() =>
      expect(
        calls.some(
          (call) =>
            call.method === "POST" &&
            call.url === "/api/threads/t-studio/runs" &&
            (call.body as { prompt?: string } | undefined)?.prompt === "/goal clear",
        ),
      ).toBe(true),
    );
  });

  it("surfaces non-active thread goal statuses when idle, live, or alongside steps and queued prompts", async () => {
    for (const [status, expectedLabel] of [
      ["paused", "Paused"],
      ["blocked", "Blocked"],
      ["budget_limited", "Budget limited"],
      ["usage_limited", "Usage limited"],
      ["complete", "Complete"],
    ] as const) {
      stubPlanFetch(null);
      const idleGoalThread: Thread = {
        ...baseThread,
        goal: { objective: `Goal in ${status}`, status },
      } as Thread;
      const idleView = render(<MissionDock thread={idleGoalThread} engine={claudeEngine} bots={[]} queued={[]} />);
      const idleDock = await screen.findByRole("region", { name: "Mission dock" });
      expect(within(idleDock).getByText(expectedLabel)).toBeVisible();
      expect(idleDock.querySelector(`[data-goal-status="${status}"]`)).toHaveTextContent(expectedLabel);
      idleView.unmount();
    }

    // Alongside plan steps and a queued item, a non-active status stays visible and never collapses to "Running".
    stubPlanFetch(samplePlan);
    const liveBlockedThread: Thread = {
      ...baseThread,
      active_run: { id: "run-2", state: "running", started_at: new Date().toISOString() } as Run,
      goal: { objective: "Finish migration safely", status: "blocked" },
    } as Thread;
    render(<MissionDock thread={liveBlockedThread} engine={claudeEngine} bots={[]} queued={[sampleQueued]} />);
    const dock = await screen.findByRole("region", { name: "Mission dock" });
    expect(within(dock).getByText("Blocked")).toBeVisible();
    expect(await within(dock).findByText("2/3 done")).toBeVisible();
    expect(within(dock).getByText("1 queued")).toBeVisible();
    expect(within(dock).queryByText("Running")).toBeNull();
  });

  it("delegates Stop to onStopBots when delegated bots are live so continuous-policy confirmation is preserved", async () => {
    const user = userEvent.setup();
    stubPlanFetch(null);
    const onStopRun = vi.fn();
    const onStopBots = vi.fn();

    render(
      <MissionDock
        thread={baseThread}
        engine={claudeEngine}
        bots={[liveBot]}
        queued={[]}
        onStopRun={onStopRun}
        onStopBots={onStopBots}
      />,
    );

    const dock = await screen.findByRole("region", { name: "Mission dock" });
    expect(within(dock).getByText("QA · Capturing screenshots")).toBeVisible();
    await user.click(within(dock).getByRole("button", { name: "Stop active bots" }));
    expect(onStopBots).toHaveBeenCalledOnce();
    expect(onStopRun).not.toHaveBeenCalled();
  });

  it("auto-expands when a queued prompt is held so Resume stays visible", async () => {
    stubPlanFetch(null);
    const heldItem: QueuedMessage = { ...sampleQueued, held: true };

    render(
      <MissionDock
        thread={baseThread}
        engine={claudeEngine}
        bots={[]}
        queued={[heldItem]}
        queuedContent={
          <QueuedMessages threadId={baseThread.id} items={[heldItem]} running={false} onChange={vi.fn()} />
        }
      />,
    );

    const dock = await screen.findByRole("region", { name: "Mission dock" });
    await waitFor(() => expect(dock).toHaveAttribute("data-mission-dock", "expanded"));
    expect(within(dock).getByRole("button", { name: "Resume" })).toBeVisible();
    expect(within(dock).queryByRole("button", { name: /^Stop/ })).toBeNull();
  });

  it("disables Stop when serviceDown or botAllStopKey is pending, and requestStopAll skips re-confirming while pending", async () => {
    stubPlanFetch(null);
    const onStopBots = vi.fn();

    const offlineView = render(
      <MissionDock
        thread={baseThread}
        engine={claudeEngine}
        bots={[liveBot]}
        queued={[]}
        serviceDown
        onStopBots={onStopBots}
      />,
    );
    const offlineStop = await screen.findByRole("button", { name: "Stop active bots" });
    expect(offlineStop).toBeDisabled();
    offlineView.unmount();

    let finishPending!: () => void;
    const inflight = new Promise<void>((resolve) => {
      finishPending = resolve;
    });
    const pendingPromise = runPendingStop(botAllStopKey(baseThread.id), () => inflight);

    render(
      <MissionDock
        thread={baseThread}
        engine={claudeEngine}
        bots={[liveBot]}
        queued={[]}
        onStopBots={onStopBots}
      />,
    );
    const stopBtn = await screen.findByRole("button", { name: "Stop active bots" });
    expect(stopBtn).toBeDisabled();

    const continuousPolicy = {
      project_id: baseThread.project_id,
      resolved_kind: "continuous",
      fallback: false,
      label: "Continuous",
      source: "project",
    } as unknown as CrewPolicyRead;
    const { result } = renderHook(() =>
      useCrewStopQueue({
        threadId: baseThread.id,
        bots: [liveBot],
        policy: continuousPolicy,
        stopBot: vi.fn(async () => ({})),
        stopAll: vi.fn(async () => ({})),
      }),
    );
    act(() => {
      result.current.requestStopAll();
    });
    expect(result.current.pendingStop).toBeNull();

    await act(async () => {
      finishPending();
      await pendingPromise;
    });
    await waitFor(() => expect(stopBtn).toBeEnabled());
  });

  it("auto-expands and focuses the queue editor textarea when thread.editQueuedMessage fires while collapsed", async () => {
    stubPlanFetch(null);

    function Harness() {
      const [editingQueue, setEditingQueue] = useState(false);
      return (
        <MissionDock
          thread={baseThread}
          engine={claudeEngine}
          bots={[]}
          queued={[sampleQueued]}
          editingQueue={editingQueue}
          queuedContent={
            <QueuedMessages
              threadId={baseThread.id}
              items={[sampleQueued]}
              running
              onChange={vi.fn()}
              onEditingChange={setEditingQueue}
            />
          }
        />
      );
    }

    render(<Harness />);
    const dock = await screen.findByRole("region", { name: "Mission dock" });
    expect(dock).toHaveAttribute("data-mission-dock", "collapsed");

    await act(async () => {
      expect(runHandlers("thread.editQueuedMessage")).toBe(true);
    });

    await waitFor(() => expect(dock).toHaveAttribute("data-mission-dock", "expanded"));
    const editor = await screen.findByLabelText("Edit queued message");
    await waitFor(() => expect(editor).toHaveFocus());
  });
});

describe("Quiet ComposerMetaFooter", () => {
  beforeEach(() => {
    installComposerTransport({
      threads: { [baseThread.id]: baseThread },
      run: { id: "r1" } as Run,
      models: { claude: claudeCatalog },
    });
  });

  it("renders project/worktree metadata and opens the real ModelPopover in active non-hero threads", async () => {
    const user = userEvent.setup();
    render(<Composer thread={baseThread} engine={claudeEngine} showContext={false} />);

    const footer = document.querySelector(".studio-composer-footer") as HTMLElement | null;
    expect(footer).not.toBeNull();
    expect(footer).toHaveTextContent("Atlas");
    expect(footer).toHaveTextContent("worktree");

    const modelBtn = within(footer!).getByRole("button", { name: /Model: Sonnet 4\.6/ });
    expect(modelBtn).toBeEnabled();
    await user.click(modelBtn);
    expect(await screen.findByRole("dialog", { name: "Choose a model" })).toBeVisible();
  });

  it("shows current checkout when thread has no worktree and omits footer in hero, side, persistent-context, and unmanaged threads", () => {
    const plainThread: Thread = { ...baseThread, worktree: null };
    const first = render(<Composer thread={plainThread} engine={claudeEngine} showContext={false} />);
    expect(first.container.querySelector(".studio-composer-footer")).toHaveTextContent("current checkout");
    first.unmount();

    const heroView = render(<Composer thread={baseThread} engine={claudeEngine} showContext />);
    expect(heroView.container.querySelector(".studio-composer-footer")).toBeNull();
    heroView.unmount();

    const sideView = render(<Composer thread={baseThread} engine={claudeEngine} showContext={false} side />);
    expect(sideView.container.querySelector(".studio-composer-footer")).toBeNull();
    sideView.unmount();

    useUi.setState({ persistentComposerContext: true });
    const persistentView = render(<Composer thread={baseThread} engine={claudeEngine} showContext={false} />);
    expect(persistentView.container.querySelector(".studio-composer-footer")).toBeNull();
    persistentView.unmount();
    useUi.setState({ persistentComposerContext: false });

    const unmanagedView = render(
      <Composer thread={{ ...baseThread, engine: "kiro" }} engine={kiroEngine} showContext={false} />,
    );
    expect(unmanagedView.container.querySelector(".studio-composer-footer")).toBeNull();
  });
});

describe("Floating workspace sheet & studio CSS contracts", () => {
  const readStripped = (rel: string) =>
    readFileSync(join(process.cwd(), rel), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");

  it("enforces token hygiene (no hardcoded hex/rgb/hsl literals) across Phase 1 studio stylesheets", () => {
    for (const rel of [
      "src/styles/studio/studioSheet.css",
      "src/features/thread/studio/studioMissionDock.css",
      "src/features/thread/studio/studioComposer.css",
    ]) {
      const css = readStripped(rel);
      expect(css, rel).not.toMatch(/#[0-9a-f]{3,8}\b/i);
      expect(css, rel).not.toMatch(/\brgba?\s*\(/i);
      expect(css, rel).not.toMatch(/\bhsla?\s*\(/i);
    }
  });

  it("applies floating inset on desktop docked layouts and resets flush on phone, IDE, settings, and narrow screens", () => {
    const sheetCss = readStripped("src/styles/studio/studioSheet.css");
    expect(sheetCss).toMatch(
      /\.shell:not\(\[data-layout="phone"\]\):not\(\[data-ide-integrated="true"\]\):not\(\[data-settings="true"\]\) > \.main\s*\{[^}]*margin:\s*8px 8px 8px 0;[^}]*border:\s*1px solid var\(--color-border\);[^}]*border-radius:\s*var\(--radius-14\);[^}]*var\(--color-shadow\)/s,
    );
    expect(sheetCss).toMatch(/\.shell\[data-nav="hidden"\][^}]*not\(:has\(> \.sidebar-slim\)\) > \.main\s*\{[^}]*margin:\s*8px;/s);
    expect(sheetCss).toMatch(
      /\.shell:is\(\[data-layout="phone"\],\s*\[data-ide-integrated="true"\],\s*\[data-settings="true"\]\) > \.main\s*\{[^}]*margin:\s*0;[^}]*border-radius:\s*0;[^}]*box-shadow:\s*none;/s,
    );
    expect(sheetCss).toMatch(
      /@media \(max-width: 640px\)\s*\{[\s\S]*\.shell\[data-nav="hidden"\][^}]*margin:\s*0;[\s\S]*border:\s*0;[\s\S]*border-radius:\s*0;[\s\S]*box-shadow:\s*none;/,
    );

    const dockCss = readStripped("src/features/thread/studio/studioMissionDock.css");
    expect(dockCss).toMatch(/@media \(max-width: 520px\)\s*\{[\s\S]*\.studio-mission-dock\s*\{/);
    expect(dockCss).toMatch(
      /@container \(max-width: 420px\)\s*\{[\s\S]*\.studio-mission-dock \.queue\s*\{[^}]*padding:\s*6px 8px;[^}]*overflow-x:\s*hidden;/,
    );
  });
});
