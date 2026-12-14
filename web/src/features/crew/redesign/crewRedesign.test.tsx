import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { DEFAULT_CREW_ROLES } from "../home/crewProfileStore";
import type { TeamSnapshot } from "../home/useCrewTeamPresence";
import { auditA11y } from "../shared/a11yAudit.test-support";
import { CrewHubPlanPeek } from "./CrewHubPlanPeek";
import { LivingCollabStrip } from "./LivingCollabStrip";
import { resolveCrewRoleCard } from "./crewRedesignModel";

function makeTeamSnapshot(overrides: Partial<TeamSnapshot> = {}): TeamSnapshot {
  return {
    presence: {},
    sessions: [],
    lastActivity: [],
    results: [],
    reactions: {},
    connection: null,
    pending: false,
    unavailable: false,
    retry: vi.fn(),
    ...overrides,
  };
}

describe("LivingCollabStrip", () => {
  it("renders the 4-bot collaboration strip with 20px BotFace avatars, active handoff connectors, and click-to-peek selection", async () => {
    const user = userEvent.setup();
    const team = makeTeamSnapshot({
      presence: {
        builder: {
          state: "working",
          label: "Building app",
          sessions: [
            {
              threadId: "t-1",
              threadTitle: "Wire Crew Hub redesign",
              botId: "build",
              botName: "Builder",
              role: "builder",
              state: "working",
              label: "Building app",
              updatedAt: "2026-12-14T20:00:00Z",
            },
          ],
        },
      },
    });
    const cards = DEFAULT_CREW_ROLES.map((role) => resolveCrewRoleCard(role, team));
    const onSelectRole = vi.fn();

    const { container } = render(
      <LivingCollabStrip
        cards={cards}
        selectedRoleId="build"
        animated
        onSelectRole={onSelectRole}
      />,
    );

    const region = screen.getByRole("region", { name: "Team collaboration" });
    expect(region).toBeVisible();
    expect(within(region).getByText("Active handoff")).toBeVisible();

    const faces = container.querySelectorAll(".cr-collab-face");
    expect(faces).toHaveLength(4);

    const activeConnectors = container.querySelectorAll(
      '.cr-collab-connector[data-active="true"]',
    );
    expect(activeConnectors.length).toBeGreaterThanOrEqual(1);

    const builderNode = within(region).getByRole("button", {
      name: /Peek Builder/i,
    });
    expect(builderNode).toHaveAttribute("aria-pressed", "true");

    const reviewerNode = within(region).getByRole("button", {
      name: /Peek Reviewer/i,
    });
    expect(reviewerNode).toHaveAttribute("aria-pressed", "false");
    await user.click(reviewerNode);
    expect(onSelectRole).toHaveBeenCalledWith("review");

    expect(auditA11y(container)).toEqual([]);
  });
});

describe("CrewHubPlanPeek", () => {
  it("renders Auto Session Plan progress, role pills, Since you left footer, and interactive Pause/Resume + Steer peek", async () => {
    const user = userEvent.setup();
    const team = makeTeamSnapshot({
      presence: {
        builder: {
          state: "working",
          label: "Building app",
          sessions: [
            {
              threadId: "t-2",
              threadTitle: "Ship Crew Hub Phase 3",
              botId: "build",
              botName: "Builder",
              role: "builder",
              state: "working",
              label: "Building app",
              updatedAt: "2026-12-14T21:00:00Z",
            },
          ],
        },
      },
      sessions: [
        {
          threadId: "t-2",
          threadTitle: "Ship Crew Hub Phase 3",
          botId: "build",
          botName: "Builder",
          role: "builder",
          state: "working",
          label: "Building app",
          updatedAt: "2026-12-14T21:00:00Z",
        },
      ],
      results: [
        {
          threadId: "t-2",
          botId: "chief",
          role: "chief_of_staff",
          workerThreadId: null,
          name: "Chief of Staff",
          title: "Scope Crew Hub Phase 3",
          label: "Done",
          updatedAt: "2026-12-14T20:30:00Z",
          reason: null,
        },
      ],
    });
    const cards = DEFAULT_CREW_ROLES.map((role) => resolveCrewRoleCard(role, team));
    const onSteerBot = vi.fn();

    const { container } = render(
      <CrewHubPlanPeek
        cards={cards}
        selectedRoleId="build"
        team={team}
        needs={undefined}
        animated
        onSteerBot={onSteerBot}
      />,
    );

    const plan = screen.getByRole("article", { name: "Auto session plan" });
    expect(within(plan).getByText(/Rev \d+ · Auto-synced/)).toBeVisible();
    const progress = within(plan).getByRole("progressbar", {
      name: "Session plan progress",
    });
    expect(Number(progress.getAttribute("aria-valuenow"))).toBeGreaterThan(0);
    expect(within(plan).getByText("Since you left")).toBeVisible();
    expect(within(plan).getByText(/1 completed · 1 running/)).toBeVisible();
    expect(plan.querySelectorAll(".cr-role-pill")).toHaveLength(4);

    const peek = screen.getByRole("article", { name: "Live peek: Builder" });
    expect(within(peek).getByText("Ship Crew Hub Phase 3")).toBeVisible();

    const pauseBtn = within(peek).getByRole("button", { name: "Pause" });
    await user.click(pauseBtn);
    expect(within(peek).getByRole("button", { name: "Resume" })).toBeVisible();
    expect(within(peek).getByText("Paused")).toBeVisible();

    await user.click(within(peek).getByRole("button", { name: "Resume" }));
    expect(within(peek).getByRole("button", { name: "Pause" })).toBeVisible();

    const steerInput = within(peek).getByRole("textbox", {
      name: "Steer Builder",
    });
    const sendBtn = within(peek).getByRole("button", { name: "Send" });
    expect(sendBtn).toBeDisabled();

    await user.type(steerInput, "Keep file size under 600 lines");
    expect(sendBtn).toBeEnabled();
    await user.click(sendBtn);

    expect(onSteerBot).toHaveBeenCalledWith(
      "build",
      "Keep file size under 600 lines",
    );
    expect(within(peek).getByText("Keep file size under 600 lines")).toBeVisible();
    expect(steerInput).toHaveValue("");

    expect(auditA11y(container)).toEqual([]);
  });
});
