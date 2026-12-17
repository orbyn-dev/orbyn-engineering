import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import type { EngineModels, EngineStatus, Project } from "../../../api/types";
import { useModelStore } from "../../../product/state/modelStore";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { auditA11y } from "../shared/a11yAudit.test-support";
import * as channel from "./crewChannelApi";
import { CrewProjectSetup } from "./CrewProjectSetup";
import { toWireProjectProfile } from "./crewProfileCodec";
import {
  CREW_PROFILES_STORAGE_KEY,
  DEFAULT_CREW_GLOBAL,
  DEFAULT_CREW_ROLES,
  useCrewProfiles,
} from "./crewProfileStore";

const project: Project = {
  id: "p-app",
  name: "orbyn-engineering",
  path: "/fixture/app",
  trusted: true,
  is_git: true,
  managed: false,
  scratch: false,
  created_at: "2026-11-01T00:00:00Z",
};

const engine = (id: string, name: string, installed = true): EngineStatus =>
  ({
    id,
    name,
    tier: "cli",
    installed,
    path: installed ? `/usr/local/bin/${id}` : null,
    version: installed ? "1.0.0" : null,
    auth: "logged_in",
    installer: "npm",
    latest: null,
    support: "supported",
    update_command: null,
    manual_hint: null,
    sign_in_command: null,
    updating: false,
    problem: null,
    capabilities: {},
  }) as unknown as EngineStatus;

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
  window.location.hash = "#/crew/setup?project=p-app";
  useModelStore.setState({ byEngine: {}, loading: {}, errors: {} });
  useCrewProfiles.setState(useCrewProfiles.getInitialState(), true);
  useWorkspace.setState({
    projects: { data: [project], error: null, loading: false },
    engines: {
      data: [
        engine("claude", "Claude Code", true),
        engine("codex", "Codex", true),
        engine("opencode", "OpenCode", true),
      ],
      error: null,
      loading: false,
    },
  });
});

describe("CrewProjectSetup", () => {
  it("renders breadcrumbs, proposal banner, 4-row role table, and workspace rules", () => {
    render(<CrewProjectSetup projectId="p-app" />);

    expect(screen.getByRole("link", { name: "Crew" })).toHaveAttribute("href", "#/crew/team");
    expect(screen.getByText("orbyn-engineering")).toBeVisible();
    expect(screen.getByText("Team setup")).toBeVisible();

    const banner = screen.getByRole("region", { name: "Chief of Staff proposal" });
    expect(banner).toHaveTextContent("Chief of Staff proposal");
    expect(banner).toHaveTextContent("Detected Claude SDK, Codex, OpenCode on this device.");
    expect(banner).toHaveTextContent("Review the suggested roles for orbyn-engineering.");

    const table = screen.getByRole("table");
    expect(within(table).getAllByRole("columnheader").map((h) => h.textContent)).toEqual([
      "Role",
      "Responsibility",
      "Model",
      "Effort",
      "Isolated",
      "Enabled",
    ]);
    expect(within(table).getAllByRole("row")).toHaveLength(5);

    const logos = Array.from(table.querySelectorAll<SVGSVGElement>(".ch-model-combo svg.provider-logo"));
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

    const rules = screen.getByRole("region", { name: "Workspace rules" });
    expect(within(rules).getByRole("radio", { name: "Isolated" })).toHaveAttribute("aria-checked", "true");
    expect(within(rules).getByRole("radio", { name: "Parallel" })).toHaveAttribute("aria-checked", "false");
    expect(within(rules).getByText("3")).toBeVisible();
    expect(within(rules).getByText("npm test")).toBeVisible();
    expect(within(rules).getByText("cargo test")).toBeVisible();
  });

  it("locks setup until a delayed profile read preserves server-only roles, checks and limit", async () => {
    const user = userEvent.setup();
    const profile = toWireProjectProfile({
      projectId: "p-app", status: "ready", useGlobalDefaults: false, workMode: "parallel",
      maxParallelBots: 1, checks: ["server-only check"],
      roles: [...DEFAULT_CREW_ROLES, { ...DEFAULT_CREW_ROLES[1]!, id: "custom-api", role: "custom", name: "Server API" }],
    }, DEFAULT_CREW_GLOBAL);
    let release!: (value: typeof profile) => void;
    const delayed = new Promise<typeof profile>((resolve) => { release = resolve; });
    const read = vi.spyOn(channel, "getProjectCrewProfile").mockReturnValueOnce(delayed);
    const put = vi.spyOn(channel, "putProjectCrewProfile");
    render(<CrewProjectSetup projectId="p-app" />);
    const save = screen.getByRole("button", { name: "Save team setup" });
    expect(save).toBeDisabled();
    await waitFor(() => expect(read).toHaveBeenCalled());
    const add = screen.getByRole("button", { name: "Add missing roles" });
    expect(add).toBeDisabled();
    expect(screen.getByRole("button", { name: "+ Add role" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Re-scan" })).toBeDisabled();
    expect(screen.getByLabelText("Enable Builder")).toBeDisabled();
    expect(screen.getByLabelText("Increase max parallel bots")).toBeDisabled();
    await user.click(add);
    await user.click(save);
    expect(put).not.toHaveBeenCalled();
    release(profile);
    await screen.findByLabelText("Role name for Server API");
    await user.click(add);
    await user.click(save);
    await waitFor(() => expect(put).toHaveBeenCalledOnce());
    const payload = put.mock.calls[0]![1];
    expect(payload.max_parallel_bots).toBe(1);
    expect(payload.checks).toEqual(["server-only check"]);
    expect(payload.roster).toContainEqual(expect.objectContaining({ id: "custom-api", name: "Server API" }));
    expect(payload.roster.filter((bot) => bot.role === "builder")).toHaveLength(1);
    expect(payload.roster).toContainEqual(expect.objectContaining({ name: "QA", provider: "codex" }));
    expect(payload.work_mode).toBe("parallel");
    read.mockRestore();
    put.mockRestore();
  });

  it.each(["getCrewSettings", "getProjectCrewProfile"] as const)(
    "requires a successful retry when %s fails instead of offering a guessed draft",
    async (method) => {
      const user = userEvent.setup();
      const read = vi.spyOn(channel, method).mockRejectedValueOnce(new Error("offline"));
      const probe = vi.spyOn(channel, "probeProjectCrewProfile");
      render(<CrewProjectSetup projectId="p-app" />);
      await screen.findByRole("alert");
      expect(screen.getByRole("button", { name: "Save team setup" })).toBeDisabled();
      expect(screen.getByRole("button", { name: "Add missing roles" })).toBeDisabled();
      expect(probe).not.toHaveBeenCalled();
      await user.click(screen.getByRole("button", { name: "Retry" }));
      await waitFor(() => expect(screen.getByRole("button", { name: "Save team setup" })).toBeEnabled());
      expect(probe).toHaveBeenCalledOnce();
      read.mockRestore();
      probe.mockRestore();
    },
  );

  it("keeps a stale saved roster intact until the person explicitly requests a new proposal", async () => {
    const profile = toWireProjectProfile({
      projectId: "p-app", status: "stale", useGlobalDefaults: false, workMode: "parallel",
      maxParallelBots: 1, checks: ["local check"],
      roles: DEFAULT_CREW_ROLES.map((role) => role.id === "build" ? { ...role, provider: "custom engine" } : role),
    }, DEFAULT_CREW_GLOBAL);
    const read = vi.spyOn(channel, "getProjectCrewProfile").mockResolvedValueOnce(profile);
    const probe = vi.spyOn(channel, "probeProjectCrewProfile");
    render(<CrewProjectSetup projectId="p-app" />);
    await screen.findByText(/Review unavailable providers/);
    expect(screen.getByRole("button", { name: "Builder model" })).toHaveAttribute("data-provider", "custom engine");
    expect(screen.getByRole("button", { name: "Re-scan" })).toBeEnabled();
    expect(probe).not.toHaveBeenCalled();
    read.mockRestore();
    probe.mockRestore();
  });

  it("adds only missing roles to the draft, focuses the first and keeps the original choices", async () => {
    const user = userEvent.setup();
    render(<CrewProjectSetup projectId="p-app" />);
    await waitFor(() => expect(screen.getByRole("button", { name: "Save team setup" })).toBeEnabled());
    await pickModel(user, "Reviewer model", "Codex");
    await user.click(screen.getByLabelText("Decrease max parallel bots"));
    await user.click(screen.getByLabelText("Decrease max parallel bots"));
    await user.click(screen.getByRole("button", { name: "Remove cargo test" }));
    await user.click(screen.getByRole("button", { name: "Remove npm test" }));
    expect(screen.getByText("1 isolated Builder · Codex Reviewer configured")).toBeVisible();
    expect(screen.getByText("Add Codex QA for Crew goals.")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Add missing roles" }));
    expect(screen.getByLabelText("Role name for QA")).toHaveFocus();
    expect(screen.getByText("Added QA. Review the roles, then save team setup.")).toBeVisible();
    expect(screen.getByRole("button", { name: "QA model" })).toHaveAttribute("data-provider", "Codex");
    expect(screen.getByLabelText("Isolated worktree for QA")).not.toBeChecked();
    expect(screen.queryByLabelText("Role name for Builder 2")).toBeNull();
    expect(screen.queryByRole("button", { name: "Add missing roles" })).toBeNull();
    expect(screen.getByText(/Set Max parallel bots/)).toBeVisible();
    expect(screen.getByText("Add project checks in Workspace rules.")).toBeVisible();
    expect(useCrewProfiles.getState().getProjectProfile("p-app").roles).toHaveLength(4);
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(useCrewProfiles.getState().getProjectProfile("p-app").roles).toHaveLength(4);
  });

  it("describes temporary Builders only in Parallel and uses the actual shared cap", async () => {
    const user = userEvent.setup();
    render(<CrewProjectSetup projectId="p-app" />);
    await waitFor(() => expect(screen.getByRole("button", { name: "Save team setup" })).toBeEnabled());
    const isolated = "Only configured bots run. Choose Parallel in Workspace rules for temporary Builders.";
    expect(screen.getByText(isolated)).toBeVisible();
    expect(screen.getByText("Parallel lets the lead add temporary Builders for independent tasks.")).toBeVisible();
    expect(screen.getByText("Includes Builders, reviewers and other active bots.")).toBeVisible();
    await user.click(screen.getByRole("radio", { name: "Parallel" }));
    expect(screen.queryByText(isolated)).toBeNull();
    expect(screen.getByText("The lead adds temporary Builders as needed, up to 3 bots total.")).toBeVisible();
    await user.click(screen.getByLabelText("Decrease max parallel bots"));
    expect(screen.getByText(/up to 2 bots total/)).toBeVisible();
    await user.click(screen.getByLabelText("Decrease max parallel bots"));
    expect(screen.queryByText(/The lead adds temporary Builders/)).toBeNull();
    expect(screen.getByText("Set Max parallel bots to at least 2 to run Builders together.")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Add missing roles" }));
    expect(screen.queryByLabelText("Role name for Builder 2")).toBeNull();
    expect(screen.getByRole("radio", { name: "Parallel" })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByLabelText("Decrease max parallel bots")).toBeDisabled();
  });

  it("retains disabled roles, preserves the draft on failure and saves verified changes on retry", async () => {
    const user = userEvent.setup();
    const put = vi.spyOn(channel, "putProjectCrewProfile").mockRejectedValueOnce(new Error("offline"));
    render(<CrewProjectSetup projectId="p-app" />);
    await waitFor(() => expect(screen.getByRole("button", { name: "Save team setup" })).toBeEnabled());
    await user.click(screen.getByLabelText("Enable Builder"));
    await user.click(screen.getByRole("button", { name: "Add missing roles" }));
    expect(screen.getByLabelText("Enable Builder")).not.toBeChecked();
    expect(screen.getByLabelText("Enable Builder 2")).toBeChecked();
    expect(screen.getByRole("button", { name: "Reviewer model" })).toHaveAttribute("data-provider", "Claude SDK");
    expect(screen.getByRole("button", { name: "Reviewer 2 model" })).toHaveAttribute("data-provider", "Codex");
    expect(put).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: "Save team setup" }));
    await screen.findByRole("alert");
    expect(window.location.hash).toContain("/crew/setup");
    expect(screen.getByLabelText("Enable Builder 2")).toBeChecked();
    expect(useCrewProfiles.getState().getProjectProfile("p-app").roles).toHaveLength(4);
    await user.click(screen.getByRole("button", { name: "Save team setup" }));
    await waitFor(() => expect(window.location.hash).toBe("#/crew/team"));
    expect(put).toHaveBeenCalledTimes(2);
    const roster = put.mock.calls[1]![1].roster;
    expect(roster.find((bot) => bot.name === "Reviewer 2")).toMatchObject({ worktree_isolated: false, provider: "codex" });
    expect(new Set(roster.map((bot) => bot.id)).size).toBe(roster.length);
    expect(roster.filter((bot) => bot.role === "builder" && bot.enabled)).toHaveLength(1);
    expect(roster.find((bot) => bot.name === "Builder 2")).toMatchObject({ worktree_isolated: true });
    expect(useCrewProfiles.getState().getProjectProfile("p-app").roles).toHaveLength(7);
    put.mockRestore();
  });

  it("keeps additions disabled until the latest scan finishes", async () => {
    let finish!: () => void;
    const pending = new Promise<void>((resolve) => { finish = resolve; });
    const probe = channel.probeProjectCrewProfile;
    const spy = vi.spyOn(channel, "probeProjectCrewProfile").mockImplementationOnce(async (...args) => {
      await pending;
      return probe(...args);
    });
    render(<CrewProjectSetup projectId="p-app" />);
    await screen.findByRole("button", { name: "Scanning…" });
    expect(screen.getByRole("button", { name: "Add missing roles" })).toBeDisabled();
    finish();
    await waitFor(() => expect(screen.getByRole("button", { name: "Add missing roles" })).toBeEnabled());
    spy.mockRestore();
  });

  it("does not silently add an alternative provider when Codex is signed out", async () => {
    useWorkspace.setState({
      engines: { data: [{ ...engine("codex", "Codex"), auth: "logged_out" }], loading: false, error: null },
    });
    render(<CrewProjectSetup projectId="p-app" />);
    expect(screen.getByText("Connect Codex to add QA and Reviewer.")).toBeVisible();
    expect(screen.getByRole("button", { name: "Add missing roles" })).toBeDisabled();
  });

  it("allows editing roles, adding a role, keyboard work-mode nav, stepper, checks, and saving", async () => {
    const user = userEvent.setup();
    const claudeEffortOption = {
      id: "effort",
      label: "Effort",
      values: [
        { id: "low", label: "Low", default: false },
        { id: "medium", label: "Medium", default: true },
        { id: "high", label: "High", default: false },
        { id: "max", label: "Max", default: false },
      ],
    };
    mock.setEngineModels("claude", {
      favorites: [],
      engine: "claude",
      source: "engine",
      fallback: false,
      error: null,
      checked_at: "2026-12-08T00:00:00Z",
      models: [
        { id: "sonnet", label: "Sonnet", description: null, is_default: true, custom: false, options: [claudeEffortOption] },
        { id: "opus", label: "Opus", description: null, is_default: false, custom: false, options: [claudeEffortOption] },
      ],
    });
    mock.setEngineModels("opencode", {
      favorites: [],
      engine: "opencode",
      source: "engine",
      fallback: false,
      error: null,
      checked_at: "2026-12-08T00:00:00Z",
      models: [
        { id: "opencode/big-pickle", label: "Big Pickle", description: null, is_default: true, custom: false, options: [] },
      ],
    });
    await Promise.all(
      ["claude", "codex", "opencode"].map((id) => useModelStore.getState().reload(id)),
    );
    render(<CrewProjectSetup projectId="p-app" />);
    await waitFor(() => expect(screen.getByRole("button", { name: "Save team setup" })).toBeEnabled());

    const researcherEffort = screen.getByLabelText("Researcher effort");
    // The safe migration persisted the role's v2 record; the effort picker now uses the v2 copy.
    await waitFor(() => expect(researcherEffort).toHaveTextContent("Provider default"));
    await user.click(researcherEffort);
    expect(screen.getAllByRole("option").map((o) => o.textContent)).toEqual(["Provider default"]);
    await user.keyboard("{Escape}");
    expect(researcherEffort).toHaveTextContent("Provider default");

    const builderTrigger = screen.getByRole("button", { name: "Builder model" });
    expect(builderTrigger.querySelector("svg.provider-logo")).toHaveAttribute("data-provider", "codex");
    await pickModel(user, "Builder model", "Antigravity");
    expect(builderTrigger.querySelector("svg.provider-logo")).toHaveAttribute("data-provider", "antigravity");
    await pickModel(user, "Builder model", "Claude SDK", "Opus");
    expect(builderTrigger.querySelector("svg.provider-logo")).toHaveAttribute("data-provider", "claude");
    expect(builderTrigger).toHaveAttribute("data-model", "opus");
    await user.click(screen.getByLabelText("Builder effort"));
    await user.click(screen.getByRole("option", { name: "Max" }));

    await user.click(screen.getByRole("button", { name: "+ Add role" }));
    expect(within(screen.getByRole("table")).getAllByRole("row")).toHaveLength(6);

    const isolatedRadio = screen.getByRole("radio", { name: "Isolated" });
    isolatedRadio.focus();
    await user.keyboard("{ArrowRight}");
    const parallelRadio = screen.getByRole("radio", { name: "Parallel" });
    expect(parallelRadio).toHaveAttribute("aria-checked", "true");
    expect(parallelRadio).toHaveAttribute("tabindex", "0");
    expect(isolatedRadio).toHaveAttribute("tabindex", "-1");

    await user.click(screen.getByRole("button", { name: "Increase max parallel bots" }));
    expect(screen.getByText("4")).toBeVisible();

    await user.click(screen.getByRole("button", { name: "Remove cargo test" }));
    expect(screen.queryByText("cargo test")).toBeNull();

    await user.click(screen.getByRole("button", { name: "+ Add check" }));
    await user.type(screen.getByLabelText("New check command"), "npm run lint{enter}");
    expect(screen.getByText("npm run lint")).toBeVisible();

    await user.click(screen.getByRole("button", { name: "Save team setup" }));

    expect(window.location.hash).toBe("#/crew/team");
    const saved = useCrewProfiles.getState().getProjectProfile("p-app");
    expect(saved.status).toBe("ready");
    expect(saved.useGlobalDefaults).toBe(false);
    expect(saved.workMode).toBe("parallel");
    expect(saved.maxParallelBots).toBe(4);
    expect(saved.checks).toEqual(["npm test", "npm run lint"]);
    expect(saved.roles).toHaveLength(5);
    expect(saved.roles.find((r) => r.id === "build")).toMatchObject({
      provider: "Claude SDK",
      model: "opus",
      effort: "Max",
    });
    expect(saved.roles.find((r) => r.id === "research")?.effort).toBe("Default");
    expect(window.localStorage.getItem(CREW_PROFILES_STORAGE_KEY)).toContain('"npm run lint"');
  });

  it("wires Re-scan to POST /api/crew/projects/{id}/profile/probe and updates profile state to proposed", async () => {
    const user = userEvent.setup();
    const fetchSpy = vi.spyOn(globalThis, "fetch");
    useWorkspace.setState({
      engines: {
        data: [engine("claude", "Claude Code", true)],
        error: null,
        loading: false,
      },
    });
    render(<CrewProjectSetup projectId="p-app" />);

    await waitFor(() => {
      expect(
        fetchSpy.mock.calls.some(
          ([url, init]) =>
            String(url).includes("/api/crew/projects/p-app/profile/probe")
            && init?.method === "POST",
        ),
      ).toBe(true);
    });

    const probeCountBeforeClick = fetchSpy.mock.calls.filter(([url]) =>
      String(url).includes("/api/crew/projects/p-app/profile/probe"),
    ).length;

    await user.click(screen.getByRole("button", { name: "Re-scan" }));
    await waitFor(() => {
      const probeCountAfterClick = fetchSpy.mock.calls.filter(([url]) =>
        String(url).includes("/api/crew/projects/p-app/profile/probe"),
      ).length;
      expect(probeCountAfterClick).toBeGreaterThan(probeCountBeforeClick);
    });
    expect(screen.getByRole("button", { name: "Builder model" })).toHaveAttribute("data-provider", "Claude SDK");
    expect(useCrewProfiles.getState().getProjectProfile("p-app").status).toBe("proposed");

    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(window.location.hash).toBe("#/crew/team");
  });

  it("displays Provider default, authoritative live engine IDs, unrecognized options, and reconciles on Re-scan", async () => {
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
    mock.setEngineModels("claude", claudeCatalog);
    useModelStore.setState({ byEngine: { claude: claudeCatalog }, loading: {}, errors: {} });
    const readyProfile = {
      projectId: "p-app",
      status: "ready" as const,
      useGlobalDefaults: false,
      workMode: "isolated" as const,
      maxParallelBots: 3,
      checks: ["npm test"],
      roles: DEFAULT_CREW_ROLES.map((role) =>
        role.id === "chief" ? { ...role, model: "legacy-fake-model" } : { ...role },
      ),
    };
    mock.crewChannel.handle(
      "PUT",
      "/api/crew/projects/p-app/profile",
      toWireProjectProfile(readyProfile, DEFAULT_CREW_GLOBAL),
    );
    useCrewProfiles.setState({
      projects: {
        "p-app": readyProfile,
      },
    });

    render(<CrewProjectSetup projectId="p-app" />);
    await waitFor(() => expect(screen.getByRole("button", { name: "Save team setup" })).toBeEnabled());

    const chiefTrigger = screen.getByRole("button", { name: "Chief of Staff model" });
    expect(chiefTrigger).toHaveAttribute("data-model", "legacy-fake-model");
    await user.click(chiefTrigger);
    const claudeGroup = within(screen.getByRole("dialog", { name: "Chief of Staff model" })).getByRole("group", { name: "Claude SDK" });
    expect(within(claudeGroup).getByRole("option", { name: "legacy-fake-model (unrecognized)" })).toHaveAttribute("aria-selected", "true");
    expect(within(claudeGroup).getByRole("option", { name: "Provider default" })).toBeInTheDocument();
    expect(within(claudeGroup).getByRole("option", { name: "Claude Opus 4.6" })).toBeInTheDocument();
    await user.keyboard("{Escape}");

    await user.click(screen.getByRole("button", { name: "Re-scan" }));
    expect(screen.getByRole("button", { name: "Chief of Staff model" })).toHaveAttribute("data-model", "claude-sonnet-4-6");
    expect(screen.getByRole("button", { name: "Builder model" })).toHaveAttribute("data-model", "default");
  });

  it("resets effort on incompatible provider switch, preserves persisted unsupported effort, and maps Codex xhigh to Extra high", async () => {
    const user = userEvent.setup();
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
                { id: "medium", label: "Medium", default: true },
                { id: "high", label: "High", default: false },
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
    mock.setEngineModels("codex", codexCatalog);
    mock.setEngineModels("opencode", opencodeCatalog);
    useModelStore.setState({
      byEngine: { codex: codexCatalog, opencode: opencodeCatalog },
      loading: {},
      errors: {},
    });
    const effortProfile = {
      projectId: "p-app",
      status: "ready" as const,
      useGlobalDefaults: false,
      workMode: "isolated" as const,
      maxParallelBots: 3,
      checks: ["npm test"],
      roles: DEFAULT_CREW_ROLES.map((role) =>
        role.id === "research" ? { ...role, effort: "High" as const } : { ...role },
      ),
    };
    mock.crewChannel.handle(
      "PUT",
      "/api/crew/projects/p-app/profile",
      toWireProjectProfile(effortProfile, DEFAULT_CREW_GLOBAL),
    );
    useCrewProfiles.setState({
      projects: {
        "p-app": effortProfile,
      },
    });

    render(<CrewProjectSetup projectId="p-app" />);
    await waitFor(() => expect(screen.getByRole("button", { name: "Save team setup" })).toBeEnabled());

    const researcherEffort = screen.getByLabelText("Researcher effort");
    expect(researcherEffort).toHaveTextContent("High (unsupported)");
    await user.click(researcherEffort);
    expect(screen.getAllByRole("option").map((o) => o.textContent)).toEqual(["Provider default", "High (unsupported)"]);
    await user.keyboard("{Escape}");

    const builderEffort = screen.getByLabelText("Builder effort");
    await user.click(builderEffort);
    expect(screen.getAllByRole("option").map((o) => o.textContent)).toEqual(["Provider default", "Low", "Medium", "High", "Extra high"]);
    await user.click(screen.getByRole("option", { name: "Extra high" }));
    expect(builderEffort).toHaveTextContent("Extra high");

    // Switching Builder from Codex (Extra high) to OpenCode (options: []) resets to Default
    await pickModel(user, "Builder model", "OpenCode", "Big Pickle");
    expect(screen.getByLabelText("Builder effort")).toHaveTextContent("Default");
    await user.click(screen.getByLabelText("Builder effort"));
    expect(screen.getAllByRole("option").map((o) => o.textContent)).toEqual(["Default"]);
    await user.keyboard("{Escape}");
  });

  it("supports editing role names, picking custom role types, toggling isolated/enabled, and removing custom roles", async () => {
    const user = userEvent.setup();
    const { container } = render(<CrewProjectSetup projectId="p-app" />);
    await waitFor(() => expect(screen.getByRole("button", { name: "Save team setup" })).toBeEnabled());

    const table = screen.getByRole("table");
    expect(table).not.toHaveAttribute("data-has-removable");

    // Add a Designer role via the role-type picker and verify writer-capable isolated switch + Remove.
    await user.click(screen.getByRole("button", { name: "New role type" })); await user.click(screen.getByRole("option", { name: "Designer" }));
    await user.click(screen.getByRole("button", { name: "+ Add role" }));
    expect(table).toHaveAttribute("data-has-removable", "true");
    expect(within(table).getByRole("switch", { name: "Isolated worktree for Designer" })).toBeChecked();
    expect(auditA11y(container)).toEqual([]);

    // Edit role name, change role type to QA, and toggle Builder isolated/enabled.
    const nameInput = within(table).getByRole("textbox", { name: "Role name for Designer" });
    await user.clear(nameInput);
    await user.type(nameInput, "UI QA");
    await user.click(within(table).getByRole("button", { name: "Role type for UI QA" })); await user.click(screen.getByRole("option", { name: "QA" }));
    await user.click(within(table).getByRole("switch", { name: "Isolated worktree for UI QA" }));
    await user.click(within(table).getByRole("switch", { name: "Enable Researcher" }));

    // Add a second custom role and remove it before saving.
    await user.click(screen.getByRole("button", { name: "New role type" })); await user.click(screen.getByRole("option", { name: "Custom" }));
    await user.click(screen.getByRole("button", { name: "+ Add role" }));
    expect(within(table).getAllByRole("row")).toHaveLength(7);
    await user.click(within(table).getByRole("button", { name: "Remove Custom" }));
    expect(within(table).getAllByRole("row")).toHaveLength(6);

    await user.click(screen.getByRole("button", { name: "Save team setup" }));
    const saved = useCrewProfiles.getState().getProjectProfile("p-app");
    expect(saved.roles.find((r) => r.id === "research")?.enabled).toBe(false);
    expect(saved.roles.find((r) => r.name === "UI QA")).toMatchObject({
      role: "qa",
      isolatedWorktree: false,
      enabled: true,
    });
  });
});
