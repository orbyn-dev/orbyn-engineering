import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import type { CrewGoal } from "../../../../generated/CrewGoal";
import type { Project } from "../../../../api/types";
import { useConnection } from "../../../../product/state/connection";
import { useModelStore } from "../../../../product/state/modelStore";
import { navigate } from "../../../../product/state/route";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { CrewSettingsPage } from "../../settings/CrewSettingsPage";
import { CrewActivityTab } from "../CrewActivityTab";
import { CrewHome } from "../CrewHome";
import { CrewProjectSetup } from "../CrewProjectSetup";
import { DEFAULT_CREW_GLOBAL, useCrewProfiles } from "../crewProfileStore";
import { buildDependencyChains } from "../goalRows";

const makeProject = (id: string, name: string): Project => ({
  id,
  name,
  path: `/workspace/${name}`,
  trusted: true,
  is_git: true,
  created_at: "2026-01-01T00:00:00Z",
  managed: false,
  scratch: false,
});

beforeEach(() => {
  const mock = installMockFetch();
  mock.reset("crew");
  window.location.hash = "#/crew/team";
  useConnection.setState({ crewPreview: true, remote: false });
  useCrewProfiles.setState({
    global: { ...DEFAULT_CREW_GLOBAL, roles: DEFAULT_CREW_GLOBAL.roles.map((r) => ({ ...r })) },
    projects: {},
  });
  useWorkspace.setState({
    projects: { data: [makeProject("p-app", "orbyn-engineering")], error: null, loading: false },
    engines: { data: [], error: null, loading: false },
  });
});

describe("Wave 5.3 Crew unification regressions", () => {
  it("UX-101: keeps Team setup topbar right controls within budget and places Re-scan in Team roles", () => {
    render(<CrewProjectSetup projectId="p-app" />);
    const headerActions = document.querySelector(".ch-header-actions") as HTMLElement;
    expect(within(headerActions).getAllByRole("button").map((btn) => btn.textContent)).toEqual([
      "Cancel",
      "Save team setup",
    ]);
    const roleSection = screen.getByRole("region", { name: "Role mapping" });
    expect(within(roleSection).getByRole("button", { name: "Re-scan" })).toBeInTheDocument();
  });

  it("UX-098: deduplicates transitive dependency edges in buildDependencyChains", () => {
    const chains = buildDependencyChains([
      { id: "1", title: "Fix date boundary", owner: "Builder 1", state: "verified", dependsOn: [] },
      { id: "2", title: "Export helper", owner: "Builder 2", state: "complete", dependsOn: ["1"] },
      { id: "3", title: "Check CSV download", owner: "QA", state: "queued", dependsOn: ["1", "2"] },
    ]);
    expect(chains).toHaveLength(1);
    expect(chains[0]!.map((node) => node.id)).toEqual(["1", "2", "3"]);
  });

  it("UX-098: omits all-zero Reviewer ledger on All tab and shows it on Reviewer tab", async () => {
    const user = userEvent.setup();
    render(
      <CrewActivityTab
        project={makeProject("p-app", "orbyn-engineering")}
        bgRead={null}
        bgError={null}
        activityData={{
          items: [
            {
              id: "rev-running",
              taskId: null,
              threadId: null,
              roleLabel: "Reviewer",
              title: "Reviewing auth flow",
              botName: "Reviewer",
              botRole: "reviewer",
              role: "review",
              plainStatus: "working",
              statusLabel: "Working",
              botState: "working",
              outcome: "running",
              active: true,
              meta: "Just now",
              errorMessage: null,
            },
          ],
          flowTasksError: null,
          unavailable: 0,
          loading: false,
          hasMore: false,
          truncated: false,
          loadOlder: () => {},
          reload: () => {},
        }}
      />,
    );
    expect(screen.queryByRole("region", { name: "Reviewer ledger" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Reviewer" }));
    expect(screen.getByRole("region", { name: "Reviewer ledger" })).toBeVisible();
  });

  it("UX-098: renders deep-linked CrewGoalActivity before Project records when route.goal is present", async () => {
    useWorkspace.setState({
      threads: {
        "t-deep": {
          id: "t-deep",
          project_id: "p-app",
          title: "Deep-linked parallel goal",
          engine_id: "claude",
          created_at: "2026-12-13T09:40:00.000Z",
          updated_at: "2026-12-13T09:41:00.000Z",
        } as never,
      },
    });
    navigate({ name: "crew", tab: "activity", repo: "p-app", goal: "t-deep" });
    const goal: CrewGoal = {
      id: "g-deep",
      baseline_head: "abc1234",
      checks: [],
      state: "completed",
      created_at: "2026-12-13T09:40:00.000Z",
      updated_at: "2026-12-13T09:41:00.000Z",
      summary: "Deep-linked goal completed",
      plan: {
        objective: "Deep-linked parallel goal",
        acceptance: "All checks pass",
        delivery: "pr",
        steps: [{ id: "1", title: "Build feature", role: "builder", kind: "work", depends_on: [] }],
      },
      attempts: [],
    };
    render(
      <CrewActivityTab
        project={makeProject("p-app", "orbyn-engineering")}
        bgRead={null}
        bgError={null}
        activityData={{
          items: [],
          goals: { "t-deep": goal },
          flowTasksError: null,
          unavailable: 0,
          loading: false,
          hasMore: false,
          truncated: false,
          loadOlder: () => {},
          reload: () => {},
        }}
      />,
    );
    const goalSection = await screen.findByRole("region", { name: "Parallel runs" });
    const recordsSection = screen.getByRole("region", { name: "Project records" });
    expect(goalSection.compareDocumentPosition(recordsSection) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("UX-098: preserves dependency cycles with shared parents/chords in buildDependencyChains", () => {
    const chains = buildDependencyChains([
      { id: "a", title: "Step A", owner: "Builder", state: "waiting", dependsOn: ["c"] },
      { id: "b", title: "Step B", owner: "Builder", state: "waiting", dependsOn: ["a"] },
      { id: "c", title: "Step C", owner: "QA", state: "waiting", dependsOn: ["a", "b"] },
    ]);
    expect(chains.length).toBeGreaterThan(0);
    expect(chains.some((chain) => chain.some((node) => node.cycle === true))).toBe(true);
  });

  it("UX-047: leaving Dashboard All projects via Back to Activity or Team resolves to a valid project", async () => {
    const user = userEvent.setup();
    render(<CrewHome initialTab="activity" initialView="dashboard" initialProjectId="p-app" />);
    const picker = screen.getByRole("button", { name: "Project" });
    await user.click(picker);
    await user.click(within(screen.getByRole("listbox", { name: "Project" })).getByRole("option", { name: "All projects" }));
    expect(picker).toHaveTextContent("All projects");

    await user.click(screen.getByRole("button", { name: "← Back to Activity" }));
    expect(screen.queryByText(/This project is unavailable/)).toBeNull();
    expect(picker).toHaveTextContent("orbyn-engineering");

    // Repeat and leave via Team tab
    await user.click(screen.getByRole("tab", { name: "Team" }));
    expect(screen.queryByText(/This project is unavailable/)).toBeNull();
    expect(picker).toHaveTextContent("orbyn-engineering");
  });

  it("UX-046: embedded Settings form resets draft on Reset to global defaults, syncs post-save, keeps single Saved status, and guards inherited defaults on model load", async () => {
    const user = userEvent.setup();
    render(<CrewSettingsPage />);
    const scopeBar = screen.getByRole("region", { name: "Settings scope" });
    await user.click(within(scopeBar).getByRole("button", { name: "Applying settings for" }));
    await user.click(screen.getByRole("option", { name: "orbyn-engineering" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Save team setup" })).toBeEnabled());

    // Loading live models must not overwrite inherited global defaults in embedded mode.
    act(() => {
      useModelStore.setState({
        byEngine: {
          claude: {
            engine: "claude",
            status: "ready",
            source: "live",
            models: [{ id: "claude-sonnet-4-6", name: "Claude Sonnet 4.6", is_default: true }],
          } as never,
        },
      });
    });
    expect(screen.getByRole("group", { name: "Max parallel bots" })).toHaveTextContent(
      String(DEFAULT_CREW_GLOBAL.maxParallelBots),
    );

    // Edit and save: post-save sync shows exactly ONE Saved status and enables Reset to global defaults.
    await user.click(screen.getByRole("button", { name: "Increase max parallel bots" }));
    await user.click(screen.getByRole("button", { name: "Save team setup" }));
    await screen.findByText("orbyn-engineering · Saved");
    expect(screen.getAllByText("orbyn-engineering · Saved")).toHaveLength(1);
    expect(screen.getByRole("group", { name: "Max parallel bots" })).toHaveTextContent(
      String(DEFAULT_CREW_GLOBAL.maxParallelBots + 1),
    );

    // Clicking Reset to global defaults immediately resets the embedded form draft to global defaults.
    await user.click(within(scopeBar).getByRole("button", { name: "Reset to global defaults" }));
    await waitFor(() =>
      expect(screen.getByRole("group", { name: "Max parallel bots" })).toHaveTextContent(
        String(DEFAULT_CREW_GLOBAL.maxParallelBots),
      ),
    );
  });
});
