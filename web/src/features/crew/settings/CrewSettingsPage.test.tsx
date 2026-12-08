import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import type { MockApi } from "../../../../mock/api";
import type { EngineModels, EngineStatus, Project } from "../../../api/types";
import { useModelStore } from "../../../product/state/modelStore";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { buildDefaultProjectProfile, DEFAULT_CREW_GLOBAL, useCrewProfiles } from "../home/crewProfileStore";
import { CrewSettingsPage } from "./CrewSettingsPage";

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

let mock: MockApi;

beforeEach(() => {
  mock = installMockFetch();
  mock.reset("crew");
  useModelStore.setState({ byEngine: {}, loading: {}, errors: {} });
  useCrewProfiles.setState({
    global: {
      ...DEFAULT_CREW_GLOBAL,
      roles: DEFAULT_CREW_GLOBAL.roles.map((role) => ({ ...role })),
    },
    projects: {},
  });
  useWorkspace.setState({
    projects: {
      data: [makeProject("p-app", "orbyn-app"), makeProject("p-web", "orbyn-web")],
      error: null,
      loading: false,
    },
    engines: { data: [], error: null, loading: false },
  });
});

describe("Settings › Crew (CrewSettingsPage)", () => {
  it("switches scope between Global defaults, live inherited defaults, and a per-project override, and resets to defaults", async () => {
    const user = userEvent.setup();
    const inheritedProfile = buildDefaultProjectProfile("p-web", DEFAULT_CREW_GLOBAL, "ready");
    inheritedProfile.useGlobalDefaults = true;
    useCrewProfiles.setState({ projects: { "p-web": inheritedProfile } });

    render(<CrewSettingsPage />);

    const scopeBar = screen.getByRole("region", { name: "Settings scope" });
    expect(within(scopeBar).getByText("Global defaults")).toBeVisible();
    expect(within(scopeBar).getByText("Choose a specific project to edit a per-project override")).toBeVisible();
    expect(screen.getByText("Applies to projects using global defaults")).toBeVisible();

    // Update global role while on All projects, then switch to p-web (useGlobalDefaults === true)
    await user.click(screen.getByRole("switch", { name: "Enable Builder" }));

    const scopeSelect = within(scopeBar).getByRole("combobox", { name: "Applying settings for" });
    await user.selectOptions(scopeSelect, "p-web");
    expect(within(scopeBar).getByText("Using global defaults")).toBeVisible();
    expect(within(scopeBar).queryByRole("button", { name: "Reset to global defaults" })).toBeNull();
    expect(screen.getByText("Using global defaults for orbyn-web")).toBeVisible();
    expect(screen.getByRole("switch", { name: "Enable Builder" })).not.toBeChecked();

    await user.selectOptions(scopeSelect, "p-app");
    expect(within(scopeBar).getByText("Not set up yet")).toBeVisible();
    expect(within(scopeBar).queryByRole("button", { name: "Reset to global defaults" })).toBeNull();

    await user.click(screen.getByRole("switch", { name: "Enable Builder" }));
    expect(useCrewProfiles.getState().projects["p-app"]?.useGlobalDefaults).toBe(false);
    expect(within(scopeBar).getByText("Project override")).toBeVisible();
    expect(screen.getByText("Custom team for orbyn-app")).toBeVisible();

    const resetButton = within(scopeBar).getByRole("button", { name: "Reset to global defaults" });
    await user.click(resetButton);
    expect(useCrewProfiles.getState().projects["p-app"]?.useGlobalDefaults).toBe(true);
    expect(useCrewProfiles.getState().projects["p-app"]?.status).toBe("unconfigured");
    expect(within(scopeBar).queryByRole("button", { name: "Reset to global defaults" })).toBeNull();
  });

  it("updates Basics segmented controls and the Auto-setup new projects switch", async () => {
    const user = userEvent.setup();
    render(<CrewSettingsPage />);

    const threadTabs = screen.getByRole("tablist", { name: "Default new thread mode" });
    const teamTab = within(threadTabs).getByRole("tab", { name: "Chief of Staff (Team)" });
    const soloTab = within(threadTabs).getByRole("tab", { name: "Solo" });
    expect(teamTab).toHaveAttribute("aria-selected", "true");
    expect(soloTab).toHaveAttribute("aria-selected", "false");

    await user.click(soloTab);
    expect(soloTab).toHaveAttribute("aria-selected", "true");
    expect(useCrewProfiles.getState().global.defaultThreadMode).toBe("solo");

    const autoSetup = screen.getByRole("switch", { name: "Auto-setup new projects" });
    await user.click(autoSetup);
    expect(useCrewProfiles.getState().global.autoSetupProjects).toBe(false);

    const animTabs = screen.getByRole("tablist", { name: "Bot face animations" });
    const expressiveTab = within(animTabs).getByRole("tab", { name: "Expressive" });
    await user.click(expressiveTab);
    expect(expressiveTab).toHaveAttribute("aria-selected", "true");
    expect(useCrewProfiles.getState().global.botAnimations).toBe("expressive");
  });

  it("renders the 4-row Default team template, Read-only vs isolated switch, and adds a custom role", async () => {
    const user = userEvent.setup();
    render(<CrewSettingsPage />);

    const table = screen.getByRole("table", { name: "Default team template" });
    const initialRows = within(table).getAllByRole("row").slice(1);
    expect(initialRows).toHaveLength(4);

    expect(within(table).getAllByText("Read-only")).toHaveLength(3);
    const builderWorktree = within(table).getByRole("switch", { name: "Isolated worktree for Builder" });
    expect(builderWorktree).toBeChecked();

    await user.click(within(table).getByRole("switch", { name: "Enable Builder" }));
    expect(useCrewProfiles.getState().global.roles.find((r) => r.id === "build")?.enabled).toBe(false);

    await user.click(screen.getByRole("button", { name: "+ Add custom role" }));
    expect(within(table).getAllByRole("row").slice(1)).toHaveLength(5);
  });

  it("renders Per-project teams CTAs linking to #/crew/setup?project=<id>, including stale status", () => {
    const customProfile = buildDefaultProjectProfile("p-app", DEFAULT_CREW_GLOBAL, "ready");
    customProfile.useGlobalDefaults = false;
    const globalProfile = buildDefaultProjectProfile("p-global", DEFAULT_CREW_GLOBAL, "ready");
    globalProfile.useGlobalDefaults = true;
    const staleProfile = buildDefaultProjectProfile("p-stale", DEFAULT_CREW_GLOBAL, "stale");
    staleProfile.useGlobalDefaults = false;

    useWorkspace.setState({
      projects: {
        data: [
          makeProject("p-app", "orbyn-app"),
          makeProject("p-global", "orbyn-global"),
          makeProject("p-stale", "orbyn-stale"),
          makeProject("p-web", "orbyn-web"),
        ],
        error: null,
        loading: false,
      },
    });

    useCrewProfiles.setState({
      projects: {
        "p-app": customProfile,
        "p-global": globalProfile,
        "p-stale": staleProfile,
      },
    });

    render(<CrewSettingsPage />);

    expect(screen.getByText("Custom team · 4 bots · Isolated")).toBeVisible();
    expect(screen.getByRole("link", { name: "Edit team" })).toHaveAttribute("href", "#/crew/setup?project=p-app");

    expect(screen.getByText("Using global defaults · 4 bots")).toBeVisible();
    expect(screen.getByRole("link", { name: "Customize" })).toHaveAttribute("href", "#/crew/setup?project=p-global");

    expect(screen.getByText("Needs re-check")).toBeVisible();
    expect(screen.getByRole("link", { name: "Re-probe" })).toHaveAttribute("href", "#/crew/setup?project=p-stale");

    expect(screen.getByText("Not set up yet")).toBeVisible();
    expect(screen.getByRole("link", { name: "Set up with Chief of Staff" })).toHaveAttribute(
      "href",
      "#/crew/setup?project=p-web",
    );
  });

  it("toggles Advanced and updates Max parallel bots, Turn limit, Clean up bot worktrees, and shows 1-level lock", async () => {
    const user = userEvent.setup();
    render(<CrewSettingsPage />);

    const advToggle = screen.getByRole("button", { name: "Advanced" });
    expect(advToggle).toHaveAttribute("aria-expanded", "false");
    await user.click(advToggle);
    expect(advToggle).toHaveAttribute("aria-expanded", "true");

    await user.click(screen.getByRole("button", { name: "Increase max parallel bots" }));
    expect(useCrewProfiles.getState().global.maxParallelBots).toBe(4);

    await user.click(screen.getByRole("button", { name: "Decrease max parallel bots" }));
    expect(useCrewProfiles.getState().global.maxParallelBots).toBe(3);

    await user.selectOptions(screen.getByRole("combobox", { name: "Turn limit per task" }), "60");
    expect(useCrewProfiles.getState().global.turnLimit).toBe(60);

    await user.selectOptions(screen.getByRole("combobox", { name: "Clean up bot worktrees" }), "manual");
    expect(useCrewProfiles.getState().global.worktreeCleanup).toBe("manual");

    expect(screen.getByText("1 level (Chief of Staff only)")).toBeVisible();
    expect(document.getElementById("crew-advanced")).not.toBeNull();
  });

  it("renders Provider default, live engine model IDs, unrecognized options, and selects live default on provider change", async () => {
    const user = userEvent.setup();
    const claudeCatalog: EngineModels = {
      engine: "claude",
      source: "engine",
      fallback: false,
      error: null,
      checked_at: "2026-12-08T00:00:00Z",
      models: [
        { id: "claude-sonnet-4-6", label: "Claude Sonnet 4.6", description: null, is_default: true, custom: false, options: [] },
        { id: "claude-opus-4-6", label: "Claude Opus 4.6", description: null, is_default: false, custom: false, options: [] },
      ],
    };
    const codexCatalog: EngineModels = {
      engine: "codex",
      source: "engine",
      fallback: false,
      error: null,
      checked_at: "2026-12-08T00:00:00Z",
      models: [
        { id: "gpt-5.3-codex", label: "GPT-5.3 Codex", description: null, is_default: true, custom: false, options: [] },
      ],
    };
    mock.setEngineModels("claude", claudeCatalog);
    mock.setEngineModels("codex", codexCatalog);
    useModelStore.setState({
      byEngine: { claude: claudeCatalog, codex: codexCatalog },
      loading: {},
      errors: {},
    });
    useCrewProfiles.getState().updateGlobalRole("chief", { model: "legacy-display-name" });
    useWorkspace.setState({
      engines: {
        data: [
          { id: "claude", name: "Claude Code", installed: true } as unknown as EngineStatus,
          { id: "codex", name: "Codex", installed: true } as unknown as EngineStatus,
        ],
        error: null,
        loading: false,
      },
    });

    render(<CrewSettingsPage />);

    const chiefModelSelect = screen.getByRole("combobox", { name: "Model for Chief of Staff" });
    expect(chiefModelSelect).toHaveValue("legacy-display-name");
    expect(
      within(chiefModelSelect).getByRole("option", { name: "legacy-display-name (unrecognized)" }),
    ).toBeInTheDocument();
    expect(
      within(chiefModelSelect).getByRole("option", { name: "Provider default" }),
    ).toHaveValue("default");

    const builderModelSelect = screen.getByRole("combobox", { name: "Model for Builder" });
    expect(builderModelSelect).toHaveValue("default");

    await user.selectOptions(
      screen.getByRole("combobox", { name: "Provider for Builder" }),
      "Claude SDK",
    );
    expect(useCrewProfiles.getState().global.roles.find((r) => r.id === "build")).toMatchObject({
      provider: "Claude SDK",
      model: "claude-sonnet-4-6",
    });

    await user.selectOptions(
      screen.getByRole("combobox", { name: "Model for Chief of Staff" }),
      "claude-opus-4-6",
    );
    expect(useCrewProfiles.getState().global.roles.find((r) => r.id === "chief")?.model).toBe(
      "claude-opus-4-6",
    );
  });
});
