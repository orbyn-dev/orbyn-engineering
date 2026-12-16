import { fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Project } from "../../../api/types";
import { useUi } from "../../../product/state/ui";
import { resetBotReactionHistory } from "../bot-faces";
import type { NeedsItem } from "../needsyou/model";
import type { NeedsState } from "../needsyou/useNeedsYou";
import { CrewActivityTab } from "./CrewActivityTab";
import type { ActivityItem } from "./crewActivityModel";
import { TeamRequests, TeamWork } from "./TeamOverview";
import type { LiveTeamSession, TeamSnapshot } from "./useCrewTeamPresence";
import type { CrewActivityData } from "./useCrewActivityData";

beforeEach(() => {
  resetBotReactionHistory();
  useUi.setState({ botAnimations: true, botAnimMode: "subtle" });
});

afterEach(() => {
  vi.restoreAllMocks();
});

function needsItem(id: string, since: number, overrides: Partial<NeedsItem> = {}): NeedsItem {
  return {
    id, kind: "approval", title: `Approve ${id}`, risk: null, undo: null, from: "reviewer",
    cost: null, since, actions: [], ref: id, thread: "t-1", workerRole: "reviewer",
    ...overrides,
  };
}

function readyNeeds(items: NeedsItem[]): NeedsState {
  return {
    status: "ready", items, hold: () => null, partial: [], noticeFailure: null, dismissFailure: null,
    answering: {}, answer: async () => true, retry: () => {}, reloadAreas: () => {}, dismiss: () => {}, areas: [],
  } as unknown as NeedsState;
}

const session: LiveTeamSession = {
  threadId: "t-1", threadTitle: "Build login", botId: "build", botName: "Builder",
  role: "builder", state: "working", label: "Building", updatedAt: "2026-12-16T00:00:00.000Z",
};

function teamSnapshot(overrides: Partial<TeamSnapshot> = {}): TeamSnapshot {
  return {
    presence: {}, sessions: [], lastActivity: [session], results: [], reactions: {},
    connection: null, pending: false, unavailable: false, retry: vi.fn(),
    ...overrides,
  } as unknown as TeamSnapshot;
}

describe("waiting and failure triggers on Needs-you rows", () => {
  it("plays one upward glance when an approval first appears and a quiet settle for a failed request", () => {
    let now = 1_000_000;
    vi.spyOn(Date, "now").mockImplementation(() => now);
    const onReview = vi.fn();
    const history = needsItem("history", now - 5000);
    const view = render(<TeamRequests needs={readyNeeds([history])} onReview={onReview} />);
    expect(view.container.querySelector("[data-reaction]")).toBeNull();

    now += 5000;
    const arrival = needsItem("arrival", now - 1000);
    view.rerender(<TeamRequests needs={readyNeeds([history, arrival])} onReview={onReview} />);
    const waitingRow = screen.getByText("Approve arrival").closest(".ch-summary-row") as HTMLElement;
    expect(waitingRow.querySelector(".bf-root")).toHaveAttribute("data-reaction", "waiting");

    now += 1000;
    const failed = needsItem("failed", now - 500, { kind: "could_not_start", title: "Builder could not start", from: "builder" });
    view.rerender(<TeamRequests needs={readyNeeds([history, arrival, failed])} onReview={onReview} />);
    const failedRow = screen.getByText("Builder could not start").closest(".ch-summary-row") as HTMLElement;
    expect(failedRow.querySelector(".bf-root")).toHaveAttribute("data-reaction", "failure");
    expect(within(failedRow).getByRole("button", { name: "Review request" })).toBeVisible();

    // Re-rendering the same request history does not replay either event.
    view.rerender(<TeamRequests needs={readyNeeds([history, arrival, failed])} onReview={onReview} />);
    expect(view.container.querySelector("[data-reaction]")).toBeNull();
  });
});

describe("lost-connection trigger in the Team tab", () => {
  it("settles last-known faces once, names the recovery, and offers Check again when the service is down", () => {
    const view = render(<TeamWork team={teamSnapshot({ connection: "service-down" })} />);
    expect(view.container.querySelector(".bf-root")).toHaveAttribute("data-reaction", "failure");
    expect(screen.getByText("Disconnected")).toBeVisible();
    const check = screen.getByRole("button", { name: "Check again" });
    expect(check).toBeVisible();
    fireEvent.click(check);
  });

  it("tells an offline person to reconnect and leaves unavailable sessions with Retry only", () => {
    const offline = render(<TeamWork team={teamSnapshot({ connection: "offline" })} />);
    expect(offline.container.querySelector(".bf-root")).toHaveAttribute("data-reaction", "failure");
    expect(screen.getByText("Offline · Reconnect to refresh sessions")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Check again" })).toBeNull();
    offline.unmount();

    const unavailable = render(<TeamWork team={teamSnapshot({ unavailable: true })} />);
    expect(unavailable.container.querySelector("[data-reaction]")).toBeNull();
    expect(screen.getByText("Some sessions are unavailable.")).toBeVisible();
    expect(screen.getByRole("button", { name: "Retry" })).toBeVisible();
  });
});

const project = { id: "p-app", name: "App", is_git: false, trusted: true } as unknown as Project;
const flowCrews = {
  status: "ready", data: [], error: null, refreshing: false,
  reload: vi.fn(), reloadNow: vi.fn(), refreshQuietly: vi.fn(), setData: vi.fn(),
} as unknown as Parameters<typeof CrewActivityTab>[0]["flowCrews"];

function activityItem(overrides: Partial<ActivityItem> = {}): ActivityItem {
  return {
    id: "run-1", taskId: "task-1", threadId: "t-1", role: "build", botRole: "builder", roleLabel: "Builder",
    botName: "Builder", title: "Build login", meta: "Builder · 10:43", plainStatus: "failed", statusLabel: "Failed",
    botState: "failed", active: false, outcome: "blocked", errorMessage: "Usage limit reached. Try again at 10:40.",
    ...overrides,
  };
}

function activityData(items: ActivityItem[]): CrewActivityData {
  return {
    items, flowTasksError: null, unavailable: 0, loading: false, hasMore: false, truncated: false,
    loadOlder: () => {}, reload: () => {},
  };
}

describe("failure and quota triggers in Activity", () => {
  it("settles a newly failed row once and keeps the specific Change model recovery action", () => {
    const view = render(
      <CrewActivityTab project={project} flowCrews={flowCrews} bgRead={null} activityData={activityData([])} />,
    );
    expect(view.container.querySelector("[data-reaction]")).toBeNull();

    view.rerender(
      <CrewActivityTab project={project} flowCrews={flowCrews} bgRead={null} activityData={activityData([activityItem()])} />,
    );
    const row = screen.getByText("Build login").closest("article") as HTMLElement;
    expect(row.querySelector(".bf-root")).toHaveAttribute("data-reaction", "failure");
    expect(within(row).getByRole("link", { name: "Change model" })).toBeVisible();
    expect(within(row).getByRole("alert")).toHaveTextContent("Usage limit reached");

    // A second poll of the same failed task does not replay the settle.
    view.rerender(
      <CrewActivityTab project={project} flowCrews={flowCrews} bgRead={null} activityData={activityData([activityItem()])} />,
    );
    expect(row.querySelector(".bf-root")).not.toHaveAttribute("data-reaction");

    // A new failed attempt is a new event.
    view.rerender(
      <CrewActivityTab project={project} flowCrews={flowCrews} bgRead={null}
        activityData={activityData([activityItem({ taskId: "task-2", errorMessage: "tests failed" })])} />,
    );
    expect(screen.getByText("Build login").closest("article")?.querySelector(".bf-root")).toHaveAttribute("data-reaction", "failure");
  });

  it("does not replay historical failures on first paint", () => {
    const view = render(
      <CrewActivityTab project={project} flowCrews={flowCrews} bgRead={null} activityData={activityData([activityItem()])} />,
    );
    expect(view.container.querySelector("[data-reaction]")).toBeNull();
    expect(screen.getByText("Change model")).toBeVisible();
  });
});
