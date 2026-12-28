import { fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Project } from "../../../../api/types";
import { useUi } from "../../../../product/state/ui";
import { resetBotReactionHistory } from "../../bot-faces";
import type { NeedsItem } from "../../needsyou/model";
import type { NeedsState } from "../../needsyou/useNeedsYou";
import { resolveCrewRoleCard } from "../../redesign/crewRedesignModel";
import { CrewActivityTab } from "../CrewActivityTab";
import type { ActivityItem } from "../crewActivityModel";
import { DEFAULT_CREW_ROLES } from "../crewProfileStore";
import { CrewTeamTab } from "../CrewTeamTab";
import { TeamRequests, TeamResults, TeamWork } from "../TeamOverview";
import type { LiveTeamSession, TeamSnapshot } from "../useCrewTeamPresence";
import type { CrewActivityData } from "../useCrewActivityData";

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
  role: "builder", state: "working", label: "Building", updatedAt: "2026-12-16T10:41:00",
};

const LAST_KNOWN = "Showing last activity from 10:41.";
const OFFLINE_SECONDARY = "Showing last activity from 10:41. Sessions refresh automatically when the device reconnects.";
const DISCONNECTED_SECONDARY = "Can’t reach Orbyn. Last updated 10:41.";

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
    const waitingRow = screen.getByText(/Approve arrival/).closest(".ch-summary-row") as HTMLElement;
    expect(waitingRow.querySelector(".bf-root")).toHaveAttribute("data-reaction", "waiting");

    now += 1000;
    const failed = needsItem("failed", now - 500, { kind: "could_not_start", title: "Builder could not start", from: "builder" });
    view.rerender(<TeamRequests needs={readyNeeds([history, arrival, failed])} onReview={onReview} />);
    const failedRow = screen.getByText(/3 requests waiting in Inbox/).closest(".ch-summary-row") as HTMLElement;
    expect(failedRow.querySelector(".bf-root")).toHaveAttribute("data-reaction", "failure");
    expect(within(failedRow).getByRole("button", { name: "Open Inbox" })).toBeVisible();

    // Re-rendering the same request history does not replay either event.
    view.rerender(<TeamRequests needs={readyNeeds([history, arrival, failed])} onReview={onReview} />);
    expect(view.container.querySelector("[data-reaction]")).toBeNull();
  });
  it("groups multiple active bots on the same thread into one Working now row with inline avatars and labels", () => {
    const grouped = teamSnapshot({
      sessions: [
        {
          threadId: "t-shared",
          threadTitle: "Implement auth middleware",
          botId: "chief",
          botName: "Chief of Staff",
          role: "chief_of_staff",
          state: "working",
          label: "Coordinating",
          updatedAt: "2026-12-12T10:00:00.000Z",
        },
        {
          threadId: "t-shared",
          threadTitle: "Implement auth middleware",
          botId: "build",
          botName: "Builder",
          role: "builder",
          state: "working",
          label: "Editing",
          updatedAt: "2026-12-12T10:05:00.000Z",
        },
      ],
    });
    render(<TeamWork team={grouped} />);
    const work = screen.getByRole("region", { name: "Working now" });
    expect(within(work).getAllByRole("button", { name: "Open session: Implement auth middleware (Chief of Staff, Builder)" })).toHaveLength(1);
    expect(work).toHaveTextContent("Chief of Staff, Builder");
    expect(work.querySelectorAll(".ch-bot-avatars .bf-root")).toHaveLength(2);
  });
});

describe("lost-connection trigger in the Team tab", () => {
  it("settles last-known faces once, names the recovery, and offers Check again when the service is down", () => {
    const view = render(<TeamWork team={teamSnapshot({ connection: "service-down" })} />);
    const face = view.container.querySelector(".bf-root")!;
    expect(face).toHaveAttribute("data-reaction", "failure");
    // A lost connection never invents a failed face: the durable face stays last-known/idle.
    expect(face).toHaveAttribute("data-state", "idle");
    // Baby-Founder faces keep the resting face: no error lenses and no crooked failed shades.
    expect(face.querySelectorAll('[data-lens-mark="error"]')).toHaveLength(0);
    expect(face.querySelector('[data-shades-failed="true"]')).toBeNull();
    expect(screen.getByText("Disconnected")).toBeVisible();
    expect(screen.getByText(DISCONNECTED_SECONDARY)).toBeVisible();
    const row = screen.getByText("Build login").closest(".ch-summary-row") as HTMLElement;
    expect(row).toHaveTextContent("Builder · Updated 10:41 · last known");
    const check = screen.getByRole("button", { name: "Check again" });
    expect(check).toBeVisible();
    fireEvent.click(check);
  });

  it("tells an offline person to reconnect with no button, leaves unavailable sessions with Retry, and names Refreshing", () => {
    const offline = render(<TeamWork team={teamSnapshot({ connection: "offline" })} />);
    const face = offline.container.querySelector(".bf-root")!;
    expect(face).toHaveAttribute("data-reaction", "failure");
    expect(face).toHaveAttribute("data-state", "idle");
    expect(screen.getByText("Offline · Reconnect to refresh sessions")).toBeVisible();
    expect(screen.getByText(OFFLINE_SECONDARY)).toBeVisible();
    expect(screen.queryByRole("button", { name: "Check again" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
    offline.unmount();

    const unavailable = render(<TeamWork team={teamSnapshot({ unavailable: true })} />);
    expect(unavailable.container.querySelector("[data-reaction]")).toBeNull();
    expect(screen.getByText("Some sessions are unavailable.")).toBeVisible();
    expect(screen.getByRole("button", { name: "Retry" })).toBeVisible();
    unavailable.unmount();

    const refreshing = render(<TeamWork team={teamSnapshot({ connection: "refreshing" })} />);
    expect(refreshing.container.querySelector("[data-reaction]")).toBeNull();
    expect(screen.getByText("Refreshing sessions…")).toBeVisible();
    expect(screen.getByText(LAST_KNOWN)).toBeVisible();
    expect(screen.queryByRole("button", { name: "Check again" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
  });

  it("maps role cards to the reviewed connection tones and keeps each responsibility line", () => {
    const cardsFor = (overrides: Partial<TeamSnapshot>) =>
      DEFAULT_CREW_ROLES.map((role) => resolveCrewRoleCard(role, teamSnapshot(overrides)));

    for (const card of cardsFor({ connection: "offline" })) {
      expect(card.pillLabel).toBe("Offline");
      expect(card.tone).toBe("waiting");
      expect(card.taskLine).toBe(card.role.responsibility);
    }
    for (const card of cardsFor({ connection: "service-down" })) {
      expect(card.pillLabel).toBe("Disconnected");
      expect(card.tone).toBe("failed");
    }
    for (const card of cardsFor({ unavailable: true })) {
      expect(card.pillLabel).toBe("Status unavailable");
      expect(card.tone).toBe("waiting");
    }
    for (const card of cardsFor({ connection: "refreshing" })) {
      expect(card.pillLabel).toBe("Refreshing…");
      expect(card.tone).toBe("working");
    }
  });
});

describe("Team tab connection frames (crew-team-offline, crew-team-disconnected)", () => {
  const renderTeam = (overrides: Partial<TeamSnapshot>) => render(
    <CrewTeamTab
      projectId="p-app"
      projects={[{ id: "p-app", name: "App" } as Project]}
      team={teamSnapshot(overrides)}
      needs={undefined}
      onReviewRequest={vi.fn()}
      onOpenSession={vi.fn()}
      onEditRole={vi.fn()}
      onSetupProject={vi.fn()}
    />,
  );

  it.each([
    ["offline", "Offline", "waiting"],
    ["service-down", "Disconnected", "failed"],
  ] as const)("keeps role-card faces static and gives %s the %s %s tone", (connection, label, tone) => {
    const view = renderTeam({ connection, lastActivity: [session] });
    expect(screen.getByRole("region", { name: "Last activity" })).toBeVisible();
    expect(screen.queryByRole("region", { name: "Working now" })).toBeNull();
    const cards = Array.from(view.container.querySelectorAll(".cr-bot-card"));
    expect(cards.length).toBeGreaterThan(0);
    for (const card of cards) {
      const face = card.querySelector(".bf-root")!;
      expect(face).toHaveAttribute("data-animated", "false");
      expect(face).not.toHaveAttribute("data-reaction");
      expect(face).toHaveAttribute("data-state", "idle");
      const pill = card.querySelector(".native-status-pill")!;
      expect(pill).toHaveAttribute("data-tone", tone);
      expect(pill).toHaveTextContent(label);
      // Responsibility line stays instead of a stale Working label.
      expect(card.textContent).not.toMatch(/Building app|Reading code|Reviewing diff/);
    }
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
    expect(within(row).getByRole("link", { name: "Change model: Build login" })).toBeVisible();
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

  it("UX-445: includes project and bot context and disambiguates repeated titles in Working now and Recent results", () => {
    const workSnap = teamSnapshot({
      sessions: [
        { ...session, threadId: "t-a", threadTitle: "Fix tests", botId: "b-1", botName: "Builder", updatedAt: "2026-12-16T10:00:00" },
        { ...session, threadId: "t-b", threadTitle: "Fix tests", botId: "b-2", botName: "Builder", updatedAt: "2026-12-16T10:00:00" },
        { ...session, threadId: "t-c", threadTitle: "Fix tests", botId: "r-1", botName: "Reviewer", role: "reviewer", updatedAt: "2026-12-16T10:05:00" },
      ],
      results: [
        { threadId: "t-r1", botId: "b-1", role: "builder", workerThreadId: null, name: "Builder", title: "Release prep", label: "Done", updatedAt: "2026-12-16T10:00:00", reason: null },
        { threadId: "t-r2", botId: "b-2", role: "builder", workerThreadId: null, name: "Builder", title: "Release prep", label: "Done", updatedAt: "2026-12-16T10:00:00", reason: null },
      ],
    });
    render(
      <>
        <TeamWork team={workSnap} projectName="orbyn-engineering" />
        <TeamResults team={workSnap} projectName="orbyn-engineering" />
      </>,
    );
    const workButtons = within(screen.getByRole("region", { name: "Working now" })).getAllByRole("button");
    const workNames = workButtons.map((btn) => btn.getAttribute("aria-label"));
    expect(workNames).toEqual([
      expect.stringMatching(/^Open session: Fix tests \(orbyn-engineering, Builder\), .*, 1 of 2$/),
      expect.stringMatching(/^Open session: Fix tests \(orbyn-engineering, Builder\), .*, 2 of 2$/),
      "Open session: Fix tests (orbyn-engineering, Reviewer)",
    ]);
    expect(new Set(workNames).size).toBe(3);
    for (const btn of workButtons) expect(btn).toHaveTextContent("Open session");

    const resultButtons = within(screen.getByRole("region", { name: "Recent results" })).getAllByRole("button");
    const resultNames = resultButtons.map((btn) => btn.getAttribute("aria-label"));
    expect(resultNames).toEqual([
      expect.stringMatching(/^Open session: Release prep \(orbyn-engineering, Builder, Done\), .*, 1 of 2$/),
      expect.stringMatching(/^Open session: Release prep \(orbyn-engineering, Builder, Done\), .*, 2 of 2$/),
    ]);
    expect(new Set(resultNames).size).toBe(2);
    for (const btn of resultButtons) expect(btn).toHaveTextContent("Open session");
  });
});
