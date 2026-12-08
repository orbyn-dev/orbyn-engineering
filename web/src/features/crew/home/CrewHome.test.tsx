import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import type { MockApi } from "../../../../mock/api";
import type { Project } from "../../../api/types";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import type { BackgroundRead } from "../autopilot/approvals/backgroundModel";
import { BotFace, BotStatusPill, toCanonicalBotRole } from "./index";
import { CrewActivityTab } from "./CrewActivityTab";
import { CrewHome } from "./CrewHome";
import {
  CREW_PROFILES_STORAGE_KEY,
  DEFAULT_CREW_ROLES,
  useCrewProfiles,
} from "./crewProfileStore";

const project = (id: string, name: string, is_git = true): Project => ({
  id,
  name,
  path: `/fixture/${id}`,
  trusted: true,
  is_git,
  managed: false,
  scratch: false,
  created_at: "2026-11-01T00:00:00Z",
});

let mock: MockApi;

beforeEach(() => {
  mock = installMockFetch();
  mock.reset("crew");
  useConnection.setState({ crewPreview: true });
  useCrewProfiles.setState(useCrewProfiles.getInitialState(), true);
  useWorkspace.setState({
    projects: {
      data: [
        project("p-app", "orbyn-engineering", true),
        project("p-notes", "local-notes", false),
      ],
      error: null,
      loading: false,
    },
  });
});

describe("canonical BotFace & BotStatusPill", () => {
  it("maps home roles and renders canonical BotFace, halo, and BotStatusPill", () => {
    expect(toCanonicalBotRole("chief")).toBe("chief_of_staff");
    expect(toCanonicalBotRole("build")).toBe("builder");
    expect(toCanonicalBotRole("review")).toBe("reviewer");
    expect(toCanonicalBotRole("research")).toBe("researcher");
    expect(toCanonicalBotRole("designer")).toBe("designer");

    const { container } = render(
      <div>
        <BotStatusPill role={toCanonicalBotRole("chief")} state="thinking" label="Planning" />
        <BotFace role={toCanonicalBotRole("chief")} state="thinking" size={56} halo />
        <BotStatusPill role={toCanonicalBotRole("build")} state="working" label="Building" />
        <BotFace role={toCanonicalBotRole("build")} state="working" size={28} halo />
        <BotFace role={toCanonicalBotRole("review")} state="waiting" size={24} halo />
        <BotFace role={toCanonicalBotRole("research")} state="failed" size={16} animated={false} />
      </div>,
    );
    expect(container.querySelectorAll(".bf-root svg")).toHaveLength(4);
    expect(screen.getByText("Planning")).toBeVisible();
    expect(screen.getByText("Building")).toBeVisible();
    expect(container.querySelector('.bf-root[data-role="chief_of_staff"]')).toHaveAttribute("data-state", "thinking");
    expect(container.querySelector('.bf-root[data-role="researcher"]')).toHaveAttribute("data-animated", "false");
  });
});

describe("CrewHome", () => {
  it("renders the 3 calm tabs, project picker, and 4-card Team grid", async () => {
    render(<CrewHome />);
    const tabs = screen.getByRole("tablist", { name: "Crew" });
    expect(within(tabs).getAllByRole("tab")).toHaveLength(3);
    expect(within(tabs).getByRole("tab", { name: "Team" })).toHaveAttribute("aria-selected", "true");

    const picker = screen.getByRole("combobox", { name: "Project" });
    expect(picker).toHaveValue("p-app");

    const team = screen.getByRole("list", { name: "Crew team" });
    const cards = within(team).getAllByRole("listitem");
    expect(cards).toHaveLength(4);
    expect(cards.map((card) => card.getAttribute("aria-label"))).toEqual([
      "Chief of Staff",
      "Builder",
      "Reviewer",
      "Researcher",
    ]);
    expect(team).toHaveTextContent("Claude SDK · Sonnet 4.6");
    expect(team).toHaveTextContent("Codex · GPT-5.4");
    expect(team).toHaveTextContent("Claude SDK · Opus 4.6");
    expect(team).toHaveTextContent("OpenCode · Gemini 2.5");

    expect(await screen.findByText("Planning")).toBeVisible();
    expect(screen.getByText("Building")).toBeVisible();
  });

  it("reflects global role updates when a project uses global defaults", () => {
    useCrewProfiles.getState().saveProjectProfile("p-app", {
      status: "ready",
      useGlobalDefaults: true,
    });
    useCrewProfiles.getState().updateGlobalRole("chief", { model: "Opus 4.6" });
    render(<CrewHome />);
    const chiefCard = screen.getByRole("listitem", { name: "Chief of Staff" });
    expect(chiefCard).toHaveTextContent("Claude SDK · Opus 4.6");
  });

  it("shows the unconfigured banner CTA and navigates to setup without mutating store status", async () => {
    const user = userEvent.setup();
    render(<CrewHome />);

    const banner = screen.getByRole("region", { name: "Project team setup" });
    expect(banner).toHaveTextContent("orbyn-engineering · New project — not set up yet");
    expect(banner).toHaveTextContent("Chief of Staff can scan this repository and propose roles.");

    await user.click(within(banner).getByRole("button", { name: "Set up with Chief of Staff" }));
    expect(window.location.hash).toBe("#/crew/setup?project=p-app");
    expect(useCrewProfiles.getState().getProjectProfile("p-app").status).toBe("unconfigured");
  });

  it("hides the setup banner when all projects are ready", () => {
    useCrewProfiles.getState().saveProjectProfile("p-app", { status: "ready" });
    useCrewProfiles.getState().saveProjectProfile("p-notes", { status: "ready" });
    render(<CrewHome />);
    expect(screen.queryByRole("region", { name: "Project team setup" })).toBeNull();
  });

  it("navigates to setup on Edit or + Add bot without mutating global roles", async () => {
    const user = userEvent.setup();
    render(<CrewHome />);
    const initialCount = useCrewProfiles.getState().global.roles.length;

    const firstCard = screen.getByRole("listitem", { name: "Chief of Staff" });
    await user.click(within(firstCard).getByRole("button", { name: "Edit" }));
    expect(window.location.hash).toBe("#/crew/setup?project=p-app");

    window.location.hash = "#/crew/team";
    await user.click(screen.getByRole("button", { name: "+ Add bot" }));
    expect(window.location.hash).toBe("#/crew/setup?project=p-app");
    expect(useCrewProfiles.getState().global.roles).toHaveLength(initialCount);
  });

  it("switches to Activity and Inbox tabs and displays live counts", async () => {
    const user = userEvent.setup();
    render(<CrewHome />);

    const activityTab = screen.getByRole("tab", { name: /^Activity/ });
    await waitFor(() => expect(activityTab).toHaveTextContent(/Activity\s*2/));
    await user.click(activityTab);
    expect(window.location.hash).toBe("#/crew/activity");
    const list = await screen.findByRole("list", { name: "Crew activity" });
    expect(within(list).getAllByRole("listitem").length).toBeGreaterThan(0);
    expect(within(list).getAllByRole("button", { name: "Stop" }).length).toBeGreaterThan(0);

    const inboxTab = screen.getByRole("tab", { name: /^Inbox/ });
    await user.click(inboxTab);
    expect(window.location.hash).toBe("#/crew/inbox");
    expect(inboxTab).toHaveAttribute("aria-selected", "true");
    await waitFor(() =>
      expect(
        screen.queryByRole("list", { name: "Needs you" }) ??
          screen.queryByText("Nothing needs you"),
      ).not.toBeNull(),
    );
  });

  it("shows Reviewer ledger, filters to Reviewer, and surfaces Fix Reviewer model on failed runs", async () => {
    const user = userEvent.setup();
    window.location.hash = "#/crew/activity?filter=reviewer";
    const bgRead: BackgroundRead = {
      crews: [
        {
          id: "bg-rev",
          project_id: "p-app",
          name: "PR review gate",
          template: "fix_failing_ci",
          trigger: { kind: "ci_failure", workflow: "ci.yml", branch: "main" },
          budget: { turns: 40, minutes: 60 },
          daily: { runs: 2, turns: 80 },
          enabled: true,
          state: "stopped",
          reviews_waiting: 1,
          daily_budget_reached: false,
          created_at: "2026-11-01T10:00:00Z",
          updated_at: "2026-11-07T14:00:00Z",
        },
      ],
      total: 1,
      runs: {
        "bg-rev": [
          {
            id: "run-rev-err",
            crew_id: "bg-rev",
            state: "stopped",
            stop_reason: "engine_error",
            turns_spent: 1,
            minutes_spent: 1,
            budget: { turns: 40, minutes: 60 },
            review_waiting: false,
            review_reason: "Reviewer model opus-unknown is not available.",
            daily_budget_reached: false,
            started_at: "2026-11-07T14:00:00Z",
            updated_at: "2026-11-07T14:01:00Z",
          },
        ],
      },
      watches: {},
    };

    render(
      <CrewActivityTab
        project={project("p-app", "orbyn-engineering", true)}
        bgRead={bgRead}
      />,
    );

    expect(screen.getByRole("button", { name: "Reviewer" })).toHaveAttribute("aria-pressed", "true");
    const ledger = screen.getByRole("region", { name: "Reviewer ledger" });
    expect(ledger).toHaveTextContent("Needs attention 1");
    expect(screen.getByText("Reviewer model opus-unknown is not available.")).toBeVisible();
    expect(screen.getByRole("link", { name: "Fix Reviewer model" })).toHaveAttribute(
      "href",
      "#/crew/setup?project=p-app",
    );

    await user.click(screen.getByRole("button", { name: "All" }));
    expect(window.location.hash).toBe("#/crew/activity");
  });

  it("shows a graceful empty state on Activity when no runs exist", async () => {
    mock.reset("crew-empty");
    const user = userEvent.setup();
    render(<CrewHome />);
    await user.click(screen.getByRole("tab", { name: "Activity" }));
    expect(await screen.findByText("No delegated runs yet")).toBeVisible();
  });

  it("persists crew profile store changes and safely recovers from corrupted storage", async () => {
    useCrewProfiles.getState().setGlobal({ maxParallelBots: 5 });
    const raw = window.localStorage.getItem(CREW_PROFILES_STORAGE_KEY);
    expect(raw).not.toBeNull();
    expect(raw).toContain('"maxParallelBots":5');

    window.localStorage.setItem(CREW_PROFILES_STORAGE_KEY, "{not valid json");
    await useCrewProfiles.persist.rehydrate();
    expect(useCrewProfiles.getState().global.roles).toHaveLength(DEFAULT_CREW_ROLES.length);

    window.localStorage.setItem(
      CREW_PROFILES_STORAGE_KEY,
      JSON.stringify({ state: { global: { maxParallelBots: "bad", roles: "invalid" }, projects: null }, version: 0 }),
    );
    await useCrewProfiles.persist.rehydrate();
    expect(useCrewProfiles.getState().global.roles).toHaveLength(DEFAULT_CREW_ROLES.length);
  });
});
