import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import type { EngineModels, EngineStatus, Project } from "../../../api/types";
import { useModelStore } from "../../../product/state/modelStore";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { toWireGlobalSettings, toWireProjectProfile } from "../home/crewProfileCodec";
import * as channel from "../home/crewChannelApi";
import { buildDefaultProjectProfile, DEFAULT_CREW_GLOBAL, useCrewProfiles, useCrewProfileWrites } from "../home/crewProfileStore";
import { auditA11y } from "../shared/a11yAudit.test-support";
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

async function pickModel(
  user: ReturnType<typeof userEvent.setup>,
  triggerLabel: string,
  provider: string,
  optionLabel = "Provider default",
) {
  await user.click(screen.getByRole("button", { name: triggerLabel }));
  const group = within(screen.getByRole("dialog", { name: triggerLabel })).getByRole("group", { name: provider });
  await user.click(within(group).getByRole("option", { name: optionLabel }));
}

beforeEach(() => {
  mock = installMockFetch();
  mock.reset("crew");
  useCrewProfileWrites.setState(new Map(), true);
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
  it("switches scope between Global defaults, live inherited defaults, and a per-project override, and persists resets to backend", async () => {
    const user = userEvent.setup();
    const inheritedProfile = buildDefaultProjectProfile("p-web", DEFAULT_CREW_GLOBAL, "ready");
    inheritedProfile.useGlobalDefaults = true;
    mock.crewChannel.handle(
      "PUT",
      "/api/crew/projects/p-web/profile",
      toWireProjectProfile(inheritedProfile, DEFAULT_CREW_GLOBAL),
    );
    useCrewProfiles.setState({ projects: { "p-web": inheritedProfile } });

    render(<CrewSettingsPage />);

    const scopeBar = screen.getByRole("region", { name: "Settings scope" });
    expect(within(scopeBar).getByText("Global defaults")).toBeVisible();
    expect(within(scopeBar).getByText("Choose a specific project to edit a per-project override")).toBeVisible();
    expect(screen.getByText("Applies to projects using global defaults")).toBeVisible();

    // Update global role while on All projects, then switch to p-web (useGlobalDefaults === true)
    await user.click(screen.getByRole("switch", { name: "Enable Builder" }));

    const scopeSelect = within(scopeBar).getByRole("button", { name: "Applying settings for" });
    await user.click(scopeSelect);
    await user.click(screen.getByRole("option", { name: "orbyn-web" }));
    expect(within(scopeBar).getByText("Using global defaults")).toBeVisible();
    expect(within(scopeBar).queryByRole("button", { name: "Reset to global defaults" })).toBeNull();
    expect(screen.getByText("Using global defaults for orbyn-web")).toBeVisible();
    expect(screen.getByRole("switch", { name: "Enable Builder" })).not.toBeChecked();

    await user.click(scopeSelect);
    await user.click(screen.getByRole("option", { name: "orbyn-app" }));
    expect(within(scopeBar).getByText("Not set up yet")).toBeVisible();
    expect(within(scopeBar).queryByRole("button", { name: "Reset to global defaults" })).toBeNull();

    await user.click(screen.getByRole("switch", { name: "Enable Builder" }));
    expect(useCrewProfiles.getState().projects["p-app"]?.useGlobalDefaults).toBe(false);
    expect(within(scopeBar).getByText("Project override")).toBeVisible();
    expect(screen.getByText("Custom team for orbyn-app")).toBeVisible();

    const resetButton = within(scopeBar).getByRole("button", { name: "Reset to global defaults" });
    await user.click(resetButton);
    expect(useCrewProfiles.getState().projects["p-app"]?.useGlobalDefaults).toBe(true);
    expect(within(scopeBar).queryByRole("button", { name: "Reset to global defaults" })).toBeNull();

    // Verify backend persisted the reset so re-hydrating does not resurrect the old override.
    await waitFor(async () => {
      const hydrated = await useCrewProfiles.getState().hydrateProject("p-app");
      expect(hydrated.useGlobalDefaults).toBe(true);
    });
  });

  it("keeps a failed global edit visible and retries only when asked", async () => {
    const user = userEvent.setup();
    render(<CrewSettingsPage />);
    await waitFor(() => expect(useCrewProfiles.getState().projects["p-app"]).toBeDefined());
    mock.fail("/api/crew/settings", 1, 503, "unavailable", "Service unavailable.", "PUT");
    const mode = within(screen.getByRole("tablist", { name: "Default mode for new threads" }));
    await user.click(mode.getByRole("tab", { name: "Solo" }));
    const scope = within(screen.getByRole("region", { name: "Settings scope" }));
    expect(await scope.findByRole("alert")).toHaveTextContent("Couldn’t save changes for All projects.");
    expect(mode.getByRole("tab", { name: "Solo" })).toHaveAttribute("aria-selected", "true");
    expect(scope.queryByText(/Saved/)).toBeNull();
    await user.click(scope.getByRole("button", { name: "Retry" }));
    expect(await scope.findByText("All projects · Saved")).toBeVisible();
    expect(mock.crewChannel.handle("GET", "/api/crew/settings")?.body).toMatchObject({ default_thread_mode: "solo" });
  });

  it("keeps an explicit mode equal to the default across a rescan and removes only that override", async () => {
    const user = userEvent.setup();
    const profile = buildDefaultProjectProfile("p-app", DEFAULT_CREW_GLOBAL, "ready");
    profile.maxParallelBots = 7;
    mock.crewChannel.handle("PUT", "/api/crew/projects/p-app/profile", toWireProjectProfile(profile, DEFAULT_CREW_GLOBAL));
    const view = render(<CrewSettingsPage />);
    const picker = () => screen.getByRole("button", { name: "Applying settings for" });
    const mode = () => within(screen.getByRole("tablist", { name: "Default mode for new threads" }));
    await waitFor(() => expect(useCrewProfiles.getState().projects["p-app"]?.maxParallelBots).toBe(7));
    await user.click(picker()); await user.click(screen.getByRole("option", { name: "orbyn-app" }));
    expect(screen.getByText("orbyn-app · Team · Inherited")).toBeVisible();
    await user.click(mode().getByRole("tab", { name: "Chief of Staff (Team)" }));
    expect(screen.getByText("orbyn-app · Team · Project override")).toBeVisible();
    await user.click(picker()); await user.click(screen.getByRole("option", { name: "All projects" }));
    await user.click(mode().getByRole("tab", { name: "Solo" }));
    await act(async () => {
      await useCrewProfiles.getState().hydrateGlobal();
      await useCrewProfiles.getState().hydrateProject("p-app");
      await useCrewProfiles.getState().probeProject("p-app");
    });
    view.unmount();
    useCrewProfiles.setState({ projects: {} });
    render(<CrewSettingsPage />);
    await user.click(picker()); await user.click(screen.getByRole("option", { name: "orbyn-app" }));
    expect(await screen.findByText("orbyn-app · Team · Project override")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Use inherited value" }));
    expect(screen.getByText("orbyn-app · Solo · Inherited")).toBeVisible();
    await act(async () => {
      const saved = await useCrewProfiles.getState().hydrateProject("p-app");
      expect(saved.defaultThreadMode).toBeNull();
      expect(saved.maxParallelBots).toBe(7);
    });
    expect(screen.queryByRole("button", { name: "Use inherited value" })).toBeNull();
  });

  it("hydrates global settings and project profiles from backend on mount instead of stale local defaults", async () => {
    const fetchSpy = vi.spyOn(globalThis, "fetch");
    mock.crewChannel.handle("PUT", "/api/crew/settings", {
      default_thread_mode: "solo",
      auto_setup_new_projects: false,
      bot_animations: "full",
      default_roster: toWireProjectProfile(
        buildDefaultProjectProfile("p-app", DEFAULT_CREW_GLOBAL, "ready"),
        DEFAULT_CREW_GLOBAL,
      ).roster,
      max_parallel_bots: 5,
      turn_budget: 60,
      cleanup_worktrees: false,
    });
    mock.crewChannel.handle("PUT", "/api/crew/projects/p-app/profile", {
      ...toWireProjectProfile(
        buildDefaultProjectProfile("p-app", DEFAULT_CREW_GLOBAL, "proposed"),
        DEFAULT_CREW_GLOBAL,
      ),
      state: "proposed",
    });

    render(<CrewSettingsPage />);

    const threadTabs = screen.getByRole("tablist", { name: "Default mode for new threads" });
    await waitFor(() => {
      expect(within(threadTabs).getByRole("tab", { name: "Solo" })).toHaveAttribute(
        "aria-selected",
        "true",
      );
    });
    expect(screen.getByRole("switch", { name: "Auto-setup new projects" })).not.toBeChecked();
    expect(screen.getByText("Proposal ready")).toBeVisible();
    expect(fetchSpy.mock.calls.some(([url]) => String(url).includes("/api/crew/settings"))).toBe(true);
    expect(
      fetchSpy.mock.calls.some(([url]) => String(url).includes("/api/crew/projects/p-app/profile")),
    ).toBe(true);
  });

  it("updates Basics segmented controls and the Auto-setup new projects switch", async () => {
    const user = userEvent.setup();
    render(<CrewSettingsPage />);

    const threadTabs = screen.getByRole("tablist", { name: "Default mode for new threads" });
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
    expect(screen.getByRole("link", { name: "Re-scan" })).toHaveAttribute("href", "#/crew/setup?project=p-stale");

    expect(screen.getByText("Not set up yet")).toBeVisible();
    expect(screen.getByRole("link", { name: "Set up with Chief of Staff" })).toHaveAttribute(
      "href",
      "#/crew/setup?project=p-web",
    );
  });

  it("toggles Advanced and updates Max parallel bots, Turn limit, and Clean up bot worktrees", async () => {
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

    await user.click(screen.getByRole("button", { name: "Turn limit per task" }));
    await user.click(screen.getByRole("option", { name: "60 turns" }));
    expect(useCrewProfiles.getState().global.turnLimit).toBe(60);

    await user.click(screen.getByRole("button", { name: "Clean up bot worktrees" }));
    await user.click(screen.getByRole("option", { name: "Manually" }));
    expect(useCrewProfiles.getState().global.worktreeCleanup).toBe("manual");

    expect(document.getElementById("crew-advanced")).not.toBeNull();
  });

  it("shows the active Advanced controls at global scope, including read-only Sub-bot delegation, and does not mount retired legacy doors", async () => {
    const user = userEvent.setup();
    render(<CrewSettingsPage />);

    await user.click(screen.getByRole("button", { name: "Advanced" }));

    expect(screen.getByRole("group", { name: "Max parallel bots" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Turn limit per task" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Clean up bot worktrees" })).toBeVisible();
    expect(screen.getByText("Sub-bot delegation")).toBeVisible(); expect(screen.getByText("1 level (Chief of Staff only)")).toBeVisible();

    expect(screen.queryByRole("region", { name: "Review capacity" })).toBeNull();
    expect(screen.queryByRole("region", { name: "Escapes" })).toBeNull();
    expect(screen.queryByRole("region", { name: "Independent oracle" })).toBeNull();
    expect(screen.queryByRole("region", { name: "Reviewer backtest" })).toBeNull();
    expect(screen.queryByRole("region", { name: "Free disk space Crew needs" })).toBeNull();
    expect(screen.queryByText(/Independent oracle|Reviewer backtest|Free disk space Crew needs/i)).toBeNull();
    expect(screen.queryByRole("link", { name: /Open Independent oracle|Open Reviewer backtest/ })).toBeNull();
    expect(document.getElementById("crew-free-disk-space")).toBeNull();
  });

  it("renders Provider default, live engine model IDs, unrecognized options, and picks Claude Sonnet 4.6 via cross-provider picker", async () => {
    const user = userEvent.setup();
    const claudeCatalog: EngineModels = {
      favorites: [],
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
      favorites: [],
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

    const chiefTrigger = screen.getByRole("button", { name: "Model for Chief of Staff" });
    expect(chiefTrigger).toHaveAttribute("data-model", "legacy-display-name");
    await user.click(chiefTrigger);
    const claudeGroup = within(screen.getByRole("dialog", { name: "Model for Chief of Staff" })).getByRole("group", { name: "Claude SDK" });
    expect(within(claudeGroup).getByRole("option", { name: "legacy-display-name (unrecognized)" })).toHaveAttribute("aria-selected", "true");
    expect(within(claudeGroup).getByRole("option", { name: "Provider default" })).toBeInTheDocument();
    await user.keyboard("{Escape}");

    expect(screen.getByRole("button", { name: "Model for Builder" })).toHaveAttribute("data-model", "default");

    await pickModel(user, "Model for Builder", "Claude SDK", "Claude Sonnet 4.6");
    expect(useCrewProfiles.getState().global.roles.find((r) => r.id === "build")).toMatchObject({
      provider: "Claude SDK",
      model: "claude-sonnet-4-6",
    });

    await pickModel(user, "Model for Chief of Staff", "Claude SDK", "Claude Opus 4.6");
    expect(useCrewProfiles.getState().global.roles.find((r) => r.id === "chief")?.model).toBe(
      "claude-opus-4-6",
    );
  });

  it("renders aligned template headers and model-aware effort options across Claude, Codex, and OpenCode", async () => {
    const user = userEvent.setup();
    const claudeCatalog: EngineModels = {
      favorites: [],
      engine: "claude",
      source: "engine",
      fallback: false,
      error: null,
      checked_at: "2026-12-08T00:00:00Z",
      models: [
        {
          id: "claude-opus-4-6",
          label: "Claude Opus 4.6",
          description: null,
          is_default: true,
          custom: false,
          options: [
            {
              id: "effort",
              label: "Effort",
              values: [
                { id: "low", label: "Low", default: false },
                { id: "medium", label: "Medium", default: true },
                { id: "high", label: "High", default: false },
                { id: "max", label: "Max", default: false },
              ],
            },
          ],
        },
      ],
    };
    const codexCatalog: EngineModels = {
      favorites: [],
      engine: "codex",
      source: "engine",
      fallback: false,
      error: null,
      checked_at: "2026-12-08T00:00:00Z",
      models: [
        {
          id: "gpt-5.3-codex",
          label: "GPT-5.3 Codex",
          description: null,
          is_default: true,
          custom: false,
          options: [
            {
              id: "effort",
              label: "Effort",
              values: [
                { id: "low", label: "Low", default: false },
                { id: "medium", label: "Medium", default: false },
                { id: "high", label: "High", default: true },
                { id: "xhigh", label: "Extra high", default: false },
              ],
            },
          ],
        },
      ],
    };
    const opencodeCatalog: EngineModels = {
      favorites: [],
      engine: "opencode",
      source: "engine",
      fallback: false,
      error: null,
      checked_at: "2026-12-08T00:00:00Z",
      models: [
        { id: "opencode/big-pickle", label: "Big Pickle", description: null, is_default: true, custom: false, options: [] },
      ],
    };
    mock.setEngineModels("claude", claudeCatalog);
    mock.setEngineModels("codex", codexCatalog);
    mock.setEngineModels("opencode", opencodeCatalog);
    useModelStore.setState({
      byEngine: { claude: claudeCatalog, codex: codexCatalog, opencode: opencodeCatalog },
      loading: {},
      errors: {},
    });
    // Seed the service's default roster with the persisted unsupported OpenCode effort, so the v2
    // selection view and the role edit agree before the screen hydrates.
    mock.crewChannel.handle(
      "PUT",
      "/api/crew/settings",
      toWireGlobalSettings({
        ...DEFAULT_CREW_GLOBAL,
        roles: DEFAULT_CREW_GLOBAL.roles.map((entry) =>
          entry.id === "research" ? { ...entry, effort: "High" as const } : { ...entry },
        ),
      }),
    );

    render(<CrewSettingsPage />);

    const table = screen.getByRole("table", { name: "Default team template" });
    const headers = within(table).getAllByRole("columnheader");
    expect(headers.map((h) => h.textContent)).toEqual([
      "Role",
      "Model",
      "Effort",
      "Isolated",
      "Enabled",
    ]);
    expect(headers[3]).toHaveAttribute("data-align", "center");
    expect(headers[4]).toHaveAttribute("data-align", "end");

    const logos = Array.from(table.querySelectorAll<SVGSVGElement>(".crew-model-combo svg.provider-logo"));
    expect(logos).toHaveLength(4);
    expect(logos.map((el) => el.getAttribute("data-provider"))).toEqual([
      "claude",
      "codex",
      "claude",
      "opencode",
    ]);
    for (const logo of logos) {
      expect(logo).toHaveAttribute("width", "14");
      expect(logo).toHaveAttribute("height", "14");
    }

    const chiefEffort = screen.getByRole("button", { name: "Effort for Chief of Staff" });
    await user.click(chiefEffort);
    expect(screen.getAllByRole("option").map((o) => o.textContent)).toEqual(["Provider default", "Low", "Medium", "High", "Max"]);
    await user.click(screen.getByRole("option", { name: "Max" }));
    await waitFor(() => expect(useCrewProfiles.getState().global.roles.find((r) => r.id === "chief")?.effort).toBe("Max"));

    const builderEffort = screen.getByRole("button", { name: "Effort for Builder" });
    await user.click(builderEffort);
    expect(screen.getAllByRole("option").map((o) => o.textContent)).toEqual(["Provider default", "Low", "Medium", "High", "Extra high"]);
    await user.click(screen.getByRole("option", { name: "Extra high" }));
    await waitFor(() => expect(useCrewProfiles.getState().global.roles.find((r) => r.id === "build")?.effort).toBe("Extra high"));

    // Persisted unsupported effort on OpenCode is preserved with "(unsupported)" label until edited
    const researcherEffort = screen.getByRole("button", { name: "Effort for Researcher" });
    expect(researcherEffort).toHaveTextContent("High (unsupported)");
    await user.click(researcherEffort);
    expect(screen.getAllByRole("option").map((o) => o.textContent)).toEqual(["Provider default", "High (unsupported)"]);
    await user.keyboard("{Escape}");

    // Switching Reviewer from Claude High to OpenCode resets effort to Default and updates ProviderLogo
    await pickModel(user, "Model for Reviewer", "OpenCode", "Big Pickle");
    expect(useCrewProfiles.getState().global.roles.find((r) => r.id === "review")?.effort).toBe("Default");
    const updatedLogos = Array.from(screen.getByRole("table", { name: "Default team template" }).querySelectorAll<SVGSVGElement>(".crew-model-combo svg.provider-logo"));
    expect(updatedLogos[2]).toHaveAttribute("data-provider", "opencode");
    const reviewerEffort = screen.getByRole("button", { name: "Effort for Reviewer" });
    await user.click(reviewerEffort);
    expect(screen.getAllByRole("option").map((o) => o.textContent)).toEqual(["Default"]);
    await user.keyboard("{Escape}");
    expect(reviewerEffort).toHaveTextContent("Default");
  });

  it("preserves activeTurnLimit, activeWorktreeCleanup, maxParallelBots, and roles across all project-scoped override handlers", async () => {
    const user = userEvent.setup();
    const globalRoles = DEFAULT_CREW_GLOBAL.roles.map((role) =>
      role.id === "review" ? { ...role, enabled: false } : { ...role },
    );
    const seededGlobal = {
      ...DEFAULT_CREW_GLOBAL,
      defaultThreadMode: "team" as const,
      maxParallelBots: 5,
      turnLimit: 60,
      worktreeCleanup: "manual" as const,
      roles: globalRoles,
    };
    const appInitial = {
      ...buildDefaultProjectProfile("p-app", DEFAULT_CREW_GLOBAL, "unconfigured"),
      useGlobalDefaults: true,
      maxParallelBots: 2,
      turnLimit: 40,
      worktreeCleanup: "on_archive" as const,
      defaultThreadMode: null,
    };
    const webInitial = {
      ...buildDefaultProjectProfile("p-web", DEFAULT_CREW_GLOBAL, "unconfigured"),
      useGlobalDefaults: true,
      maxParallelBots: 2,
      turnLimit: 40,
      worktreeCleanup: "on_archive" as const,
      defaultThreadMode: null,
    };
    mock.crewChannel.handle("PUT", "/api/crew/settings", toWireGlobalSettings(seededGlobal));
    mock.crewChannel.handle(
      "PUT",
      "/api/crew/projects/p-app/profile",
      toWireProjectProfile(appInitial, seededGlobal),
    );
    mock.crewChannel.handle(
      "PUT",
      "/api/crew/projects/p-web/profile",
      toWireProjectProfile(webInitial, seededGlobal),
    );
    useCrewProfiles.setState({
      global: seededGlobal,
      projects: {
        "p-app": appInitial,
        "p-web": webInitial,
      },
    });

    render(<CrewSettingsPage />);
    const scopeBar = screen.getByRole("region", { name: "Settings scope" });
    const scopeSelect = within(scopeBar).getByRole("button", { name: "Applying settings for" });

    // Select p-app and toggle Default mode for new threads -> must keep displayed global turnLimit/worktreeCleanup/maxParallelBots/roles.
    await user.click(scopeSelect); await user.click(screen.getByRole("option", { name: "orbyn-app" }));
    const threadTabs = screen.getByRole("tablist", { name: "Default mode for new threads" });
    await user.click(within(threadTabs).getByRole("tab", { name: "Solo" }));

    const appProfile = useCrewProfiles.getState().projects["p-app"];
    expect(appProfile).toMatchObject({
      useGlobalDefaults: false,
      status: "ready",
      defaultThreadMode: "solo",
      turnLimit: 60,
      worktreeCleanup: "manual",
      maxParallelBots: 5,
    });
    expect(appProfile?.roles.find((r) => r.id === "review")?.enabled).toBe(false);
    expect(useCrewProfiles.getState().global.defaultThreadMode).toBe("team");

    // Select p-web and edit via sibling handlers (maxParallelBots, turnLimit, cleanup, updateRole, addRole, removeRole).
    await user.click(scopeSelect); await user.click(screen.getByRole("option", { name: "orbyn-web" }));
    await user.click(screen.getByRole("button", { name: "Advanced" }));
    await user.click(screen.getByRole("button", { name: "Increase max parallel bots" }));

    expect(useCrewProfiles.getState().projects["p-web"]).toMatchObject({
      useGlobalDefaults: false,
      maxParallelBots: 6,
      turnLimit: 60,
      worktreeCleanup: "manual",
    });
    expect(useCrewProfiles.getState().projects["p-web"]?.roles.find((r) => r.id === "review")?.enabled).toBe(false);

    await user.click(screen.getByRole("button", { name: "Turn limit per task" })); await user.click(screen.getByRole("option", { name: "24 turns" }));
    await user.click(screen.getByRole("button", { name: "Clean up bot worktrees" })); await user.click(screen.getByRole("option", { name: "When task finishes" }));
    await user.click(screen.getByRole("switch", { name: "Enable Builder" }));
    await user.click(screen.getByRole("button", { name: "New role type" })); await user.click(screen.getByRole("option", { name: "Designer" }));
    await user.click(screen.getByRole("button", { name: "+ Add custom role" }));

    const webAfterAdd = useCrewProfiles.getState().projects["p-web"];
    expect(webAfterAdd).toMatchObject({
      maxParallelBots: 6,
      turnLimit: 24,
      worktreeCleanup: "on_complete",
    });
    expect(webAfterAdd?.roles.find((r) => r.id === "build")?.enabled).toBe(false);
    expect(webAfterAdd?.roles.some((r) => r.role === "design")).toBe(true);

    // Global defaults remain untouched by project-scoped edits.
    expect(useCrewProfiles.getState().global).toMatchObject({
      maxParallelBots: 5,
      turnLimit: 60,
      worktreeCleanup: "manual",
    });
  });

  it("lets users pick design/qa/custom role types, toggle isolatedWorktree on writer roles, and remove custom roles", async () => {
    const user = userEvent.setup();
    const { container } = render(<CrewSettingsPage />);

    const table = screen.getByRole("table", { name: "Default team template" });
    expect(table).not.toHaveAttribute("data-has-removable");

    await user.click(screen.getByRole("button", { name: "New role type" })); await user.click(screen.getByRole("option", { name: "Designer" }));
    await user.click(screen.getByRole("button", { name: "+ Add custom role" }));

    expect(table).toHaveAttribute("data-has-removable", "true");
    expect(container.querySelector('.crew-role-dot[data-role="design"]')).not.toBeNull();
    const designerWorktree = within(table).getByRole("switch", {
      name: "Isolated worktree for Designer",
    });
    expect(designerWorktree).toBeChecked();
    await user.click(designerWorktree);
    expect(
      useCrewProfiles.getState().global.roles.find((r) => r.role === "design")?.isolatedWorktree,
    ).toBe(false);

    // Switching inline role type to QA keeps isolated worktree toggle and applies qa dot.
    const roleTypeSelect = within(table).getByRole("button", { name: "Role type for Designer" });
    await user.click(roleTypeSelect); await user.click(screen.getByRole("option", { name: "QA" }));
    expect(container.querySelector('.crew-role-dot[data-role="qa"]')).not.toBeNull();
    expect(
      within(table).getByRole("switch", { name: "Isolated worktree for Designer" }),
    ).not.toBeChecked();

    // Switching inline role type to Reviewer turns it Read-only.
    await user.click(roleTypeSelect); await user.click(screen.getByRole("option", { name: "Reviewer" }));
    expect(
      within(table).queryByRole("switch", { name: "Isolated worktree for Designer" }),
    ).toBeNull();

    // Switching inline role type to Custom restores isolatedWorktree switch (checked by default from read-only).
    await user.click(roleTypeSelect); await user.click(screen.getByRole("option", { name: "Custom" }));
    expect(
      within(table).getByRole("switch", { name: "Isolated worktree for Designer" }),
    ).toBeChecked();
    expect(auditA11y(container)).toEqual([]);

    // Removing the custom role restores table column layout without data-has-removable.
    await user.click(within(table).getByRole("button", { name: "Remove Designer" }));
    expect(within(table).getAllByRole("row").slice(1)).toHaveLength(4);
    expect(table).not.toHaveAttribute("data-has-removable");
  });

  it("supports selecting DeepSeek as a Crew provider with its ProviderLogo and live v2 effort options", async () => {
    const user = userEvent.setup();
    const deepseekCatalog: EngineModels = {
      favorites: [],
      engine: "deepseek",
      source: "engine",
      fallback: false,
      error: null,
      checked_at: "2026-12-13T00:00:00Z",
      models: [
        {
          id: "deepseek-reasoner",
          label: "DeepSeek Reasoner",
          description: null,
          is_default: true,
          custom: false,
          options: [],
        },
      ],
      options: [
        {
          id: "effort",
          label: "Reasoning effort",
          values: [
            { id: "low", label: "Low", default: false },
            { id: "medium", label: "Medium", default: true },
            { id: "high", label: "High", default: false },
          ],
        },
      ],
    };
    mock.setEngineModels("deepseek", deepseekCatalog);
    useModelStore.setState({
      byEngine: { deepseek: deepseekCatalog },
      loading: {},
      errors: {},
    });

    render(<CrewSettingsPage />);

    const table = screen.getByRole("table", { name: "Default team template" });
    await pickModel(user, "Model for Researcher", "DeepSeek", "DeepSeek Reasoner");

    expect(useCrewProfiles.getState().global.roles.find((r) => r.id === "research")).toMatchObject({
      provider: "DeepSeek",
      model: "deepseek-reasoner",
    });
    const logos = Array.from(table.querySelectorAll<SVGSVGElement>(".crew-model-combo svg.provider-logo"));
    expect(logos[3]).toHaveAttribute("data-provider", "deepseek");

    const putGlobal = vi.spyOn(channel, "putGlobalBotSelection");
    const researcherEffort = screen.getByRole("button", { name: "Effort for Researcher" });
    await user.click(researcherEffort);
    expect(screen.getAllByRole("option").map((o) => o.textContent)).toEqual(["Provider default", "Low", "Medium", "High"]);
    await user.click(screen.getByRole("option", { name: "High" }));
    await waitFor(() => expect(putGlobal).toHaveBeenCalled());
    const researchCall = putGlobal.mock.calls.find(([botId]) => botId === "research");
    expect(researchCall?.[1]).toMatchObject({
      version: 2,
      provider: "deepseek",
      model: "deepseek-reasoner",
      effort: { id: "high", label: "High" },
    });
    expect(researchCall?.[1].identity).toBeUndefined();
    expect(researchCall?.[1].legacy_original).toBeUndefined();
  });
});
