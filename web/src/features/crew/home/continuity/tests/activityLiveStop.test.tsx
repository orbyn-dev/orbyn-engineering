import { act, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Project } from "../../../../../api/types";
import type { CrewPolicyRead } from "../../../../../generated/CrewPolicyRead";
import type { ThreadBotsResponse } from "../../../../../generated/ThreadBotsResponse";
import type { ThreadSessionView } from "../../../../../generated/ThreadSessionView";
import { useConnection } from "../../../../../product/state/connection";
import { useUi } from "../../../../../product/state/ui";
import { useWorkspace } from "../../../../../product/state/workspace";
import { installMockFetch } from "../../../../../test-support";
import { CrewActivityTab } from "../../CrewActivityTab";
import type { ActivityItem } from "../../crewActivityModel";
import { useCrewProfiles } from "../../crewProfileStore";
import type { CrewActivityData } from "../../useCrewActivityData";
import type { useFlowCrews } from "../../../flow/live/useFlow";
import { clearLiveHumanStopsForTest, markLiveHumanStop } from "../../../shared/liveStop";

const project: Project = {
  id: "p-app", name: "orbyn-engineering", path: "/fixture/p-app", trusted: false, is_git: true,
  managed: false, scratch: false, created_at: "2026-11-01T00:00:00Z",
};

const finite: CrewPolicyRead = {
  saved_policy: { mode: "finite", version: 1 }, effective_policy: { mode: "finite", version: 1 },
  fallback: false, turn_budget: 20, chief_wake_ceiling: 4,
};

const session = {
  thread_id: "t-live",
  policy: finite,
  workers: [{ bot_id: "build", bot_name: "Builder", group: "settled", status_label: "Stopped", stop_code: "stopped", queue_depth: 0, source: "channel" }],
} as unknown as ThreadSessionView;

const bots = { thread_id: "t-live", state: "idle", bots: [], goal: null, goal_status: null, policy: finite } as unknown as ThreadBotsResponse;

const item = {
  id: "task-live", taskId: "task-live", threadId: "t-live", role: "build", botRole: "builder",
  botName: "Builder", title: "Live stop", meta: "Running", plainStatus: "working", statusLabel: "Working",
  botState: "working", active: true, outcome: "running", errorMessage: null,
  bots: [{ id: "build", threadId: "t-live", name: "Builder", role: "build", botRole: "builder", status: "working", summary: null }],
} as ActivityItem;

const activityData: CrewActivityData = {
  items: [item], goals: {}, flowTasksError: null, unavailable: 0, loading: false,
  hasMore: false, truncated: false, loadOlder: vi.fn(), reload: vi.fn(),
};

const flowCrews = {
  status: "ready", data: [], error: null, refreshing: false,
  reload: vi.fn(), reloadNow: vi.fn(), refreshQuietly: vi.fn(), setData: vi.fn(),
} as unknown as ReturnType<typeof useFlowCrews>;

beforeEach(() => {
  installMockFetch().reset("crew-decisions");
  window.location.hash = "#/crew/activity?repo=p-app";
  useConnection.setState({ crewPreview: true, remote: false });
  useUi.setState({ botAnimations: false });
  useCrewProfiles.setState(useCrewProfiles.getInitialState(), true);
  useWorkspace.setState({ threads: {}, projects: { data: [project], error: null, loading: false } });
  clearLiveHumanStopsForTest();
  const baseFetch = globalThis.fetch;
  vi.stubGlobal("fetch", async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
    if (url.includes("/api/crew/threads/t-live/session")) return Response.json(session);
    if (url.includes("/api/crew/threads/t-live/bots")) return Response.json(bots);
    return baseFetch(input, init);
  });
});

afterEach(() => {
  clearLiveHumanStopsForTest();
});

describe("Activity run rows live human-stop subscription", () => {
  it("re-renders the stopped row as Stopped by you when the shared live-stop store changes", async () => {
    render(<CrewActivityTab project={project} flowCrews={flowCrews} bgRead={null} activityData={activityData} proofRows={[]} />);
    const list = await screen.findByRole("list", { name: "Run state" });
    await waitFor(() => expect(within(list).getByText("Builder stopped")).toBeVisible());
    expect(list).not.toHaveTextContent("Stopped by you");
    await act(async () => {
      markLiveHumanStop("t-live", "build");
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
    await waitFor(() => expect(screen.getByRole("list", { name: "Run state" })).toHaveTextContent("Stopped · Stopped by you"));
  });
});
