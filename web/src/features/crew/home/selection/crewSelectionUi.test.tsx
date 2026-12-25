import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { BotSelectionView } from "../../../../generated/BotSelectionView";
import type { EngineModels, EngineStatus, Project } from "../../../../api/types";
import { useModelStore } from "../../../../product/state/modelStore";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import * as channel from "../crewChannelApi";
import { CrewProjectSetup } from "../CrewProjectSetup";
import { CrewSetupRoleTable } from "../CrewSetupRoleTable";
import { useCrewProfiles, useCrewProfileWrites, type CrewRoleConfig } from "../crewProfileStore";
import { CrewSettingsPage } from "../../settings/CrewSettingsPage";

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

const engine = (id: string, name: string): EngineStatus =>
  ({
    id,
    name,
    tier: "cli",
    installed: true,
    path: `/usr/local/bin/${id}`,
    version: "1.0.0",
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

const claudeModels = {
  favorites: [],
  engine: "claude",
  source: "engine",
  error: null,
  fallback: false,
  checked_at: "",
  models: [
    {
      id: "sonnet-4.6",
      label: "Sonnet 4.6",
      description: null,
      is_default: true,
      custom: false,
      input_modalities: ["text"],
      options: [
        {
          id: "effort",
          label: "Reasoning effort",
          values: [
            { id: "low", label: "Low", default: false, description: null },
            { id: "medium", label: "Medium", default: true, description: null },
            { id: "high", label: "High", default: false, description: null },
            { id: "max", label: "Max", default: false, description: null },
            { id: "ultracode", label: "Ultracode", default: false, description: null },
          ],
        },
      ],
    },
  ],
} as unknown as EngineModels;

const ambiguousView: BotSelectionView = {
  record: null,
  resolved: {
    provider: "claude",
    model: "sonnet-4.6",
    options: {},
    ambiguous: true,
    legacy_original: "Extra high",
    from_record: false,
  },
};

const plainView = (provider: string): BotSelectionView => ({
  record: null,
  resolved: { provider, options: {}, ambiguous: false, from_record: false },
});

const role: CrewRoleConfig = {
  id: "chief",
  role: "chief",
  name: "Chief of Staff",
  responsibility: "",
  provider: "Claude SDK",
  model: "sonnet-4.6",
  effort: "Extra high",
  isolatedWorktree: false,
  enabled: true,
  faceStyle: "mochi",
};

describe("Crew selection in the role table", () => {
  it("shows Choose effort/model and offers live ids instead of defaulting an ambiguous legacy label", async () => {
    const user = userEvent.setup();
    const onEffortChange = vi.fn();
    const onUpdateRole = vi.fn();
    const { rerender } = render(
      <CrewSetupRow onEffortChange={onEffortChange} onUpdateRole={onUpdateRole} />,
    );

    expect(screen.getByRole("status")).toHaveTextContent("Choose effort/model");
    const effort = screen.getByLabelText("Chief of Staff effort");
    expect(effort).toHaveTextContent("Choose effort");
    await user.click(effort);
    expect(screen.getByRole("option", { name: "Low" })).toBeVisible();
    expect(screen.getByRole("option", { name: "Ultracode" })).toBeVisible();
    expect(screen.queryByRole("option", { name: "Extra high" })).toBeNull();
    await user.click(screen.getByRole("option", { name: "High" }));
    expect(onEffortChange).toHaveBeenCalledWith("chief", "high");
    // The live pick goes through the guarded v2 action only; the parent updates legacy after it succeeds.
    expect(onUpdateRole).not.toHaveBeenCalled();

    rerender(
      <CrewSetupRoleTable
        roles={[role]}
        providerOptions={["Claude SDK"]}
        byEngine={{ claude: claudeModels }}
        animated={false}
        liveModelsFor={() => claudeModels.models}
        onUpdateRole={onUpdateRole}
        onRemoveRole={vi.fn()}
        selectionViews={{ chief: ambiguousView }}
        selectionEfforts={{ chief: "high" }}
        onEffortChange={onEffortChange}
      />,
    );
    expect(screen.queryByRole("status")).toBeNull();
    expect(screen.getByLabelText("Chief of Staff effort")).toHaveTextContent("High");
  });
});

function CrewSetupRow({
  onEffortChange,
  onUpdateRole,
}: {
  onEffortChange: (id: string, effortId: string | null) => void;
  onUpdateRole: (id: string, patch: Partial<CrewRoleConfig>) => void;
}) {
  return (
    <CrewSetupRoleTable
      roles={[role]}
      providerOptions={["Claude SDK"]}
      byEngine={{ claude: claudeModels }}
      animated={false}
      liveModelsFor={() => claudeModels.models}
      onUpdateRole={onUpdateRole}
      onRemoveRole={vi.fn()}
      selectionViews={{ chief: ambiguousView }}
      selectionEfforts={{}}
      onEffortChange={onEffortChange}
    />
  );
}

describe("Crew setup selection save", () => {
  let mock: ReturnType<typeof installMockFetch>;

  beforeEach(() => {
    mock = installMockFetch();
    mock.setEngineModels("claude", claudeModels);
    window.location.hash = "#/crew/setup?project=p-app";
    useModelStore.setState({ byEngine: {}, loading: {}, errors: {} });
    useCrewProfiles.setState(useCrewProfiles.getInitialState(), true);
    useWorkspace.setState({
      projects: { data: [project], error: null, loading: false },
      engines: { data: [engine("claude", "Claude Code"), engine("codex", "Codex")], error: null, loading: false },
    });
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("blocks a silent save while ambiguous, then saves the profile and PUTs a v2 record with the chosen effort", async () => {
    const user = userEvent.setup();
    const getSelection = vi.spyOn(channel, "getBotSelection").mockImplementation(async (_project, botId) =>
      botId === "chief" ? ambiguousView : plainView("codex"),
    );
    const putProfile = vi.spyOn(channel, "putProjectCrewProfile");
    const putSelection = vi.spyOn(channel, "putBotSelection").mockImplementation(
      async (_project, _botId, selection) => ({
        record: selection,
        resolved: {
          provider: selection.provider,
          model: selection.model,
          effort: selection.effort?.id,
          options: selection.options ?? {},
          ambiguous: false,
          from_record: true,
        },
      }),
    );

    render(<CrewProjectSetup projectId="p-app" />);
    const save = screen.getByRole("button", { name: "Save team setup" });
    await waitFor(() => expect(save).toBeEnabled());
    await waitFor(() => expect(getSelection).toHaveBeenCalled());
    await waitFor(() => expect(useModelStore.getState().byEngine.claude?.models.length ?? 0).toBeGreaterThan(0));
    const effortControl = await screen.findByLabelText("Chief of Staff effort");
    expect(effortControl).toHaveTextContent("Choose effort");
    expect(await screen.findByText("Choose effort/model")).toBeVisible();

    await user.click(save);
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Choose effort/model for Chief of Staff before saving.",
    );
    expect(putProfile).not.toHaveBeenCalled();
    expect(putSelection).not.toHaveBeenCalled();
    expect(window.location.hash).toContain("/crew/setup");

    const effort = screen.getByLabelText("Chief of Staff effort");
    await user.click(effort);
    await user.click(screen.getByRole("option", { name: "High" }));
    expect(screen.queryByText("Choose effort/model")).toBeNull();
    await user.click(save);
    await waitFor(() => expect(window.location.hash).toBe("#/crew/team"));
    expect(putProfile).toHaveBeenCalledOnce();
    expect(putSelection).toHaveBeenCalledOnce();
    const [projectId, botId, selection] = putSelection.mock.calls[0]!;
    expect(projectId).toBe("p-app");
    expect(botId).toBe("chief");
    expect(selection).toMatchObject({
      version: 2,
      provider: "claude",
      model: "sonnet-4.6",
      effort: { id: "high", label: "High" },
    });
  });

  it("does not block saving the team for a disabled bot with an ambiguous selection", async () => {
    const user = userEvent.setup();
    vi.spyOn(channel, "getBotSelection").mockImplementation(async (_project, botId) =>
      botId === "chief" ? ambiguousView : plainView("codex"),
    );
    const putProfile = vi.spyOn(channel, "putProjectCrewProfile");
    const putSelection = vi.spyOn(channel, "putBotSelection");
    render(<CrewProjectSetup projectId="p-app" />);
    const save = screen.getByRole("button", { name: "Save team setup" });
    await waitFor(() => expect(save).toBeEnabled());
    expect(await screen.findByText("Choose effort/model")).toBeVisible();
    await user.click(screen.getByLabelText("Enable Chief of Staff"));
    expect(screen.getByLabelText("Enable Chief of Staff")).not.toBeChecked();
    await user.click(save);
    await waitFor(() => expect(window.location.hash).toBe("#/crew/team"));
    expect(putProfile).toHaveBeenCalledOnce();
    expect(putSelection).not.toHaveBeenCalled();
  });

  it("reports a post-profile selection refusal honestly and rolls back earlier selection writes", async () => {
    const user = userEvent.setup();
    vi.spyOn(channel, "getBotSelection").mockImplementation(async (_project, botId) =>
      botId === "chief" ? ambiguousView : plainView("codex"),
    );
    const putProfile = vi.spyOn(channel, "putProjectCrewProfile");
    const putSelection = vi
      .spyOn(channel, "putBotSelection")
      .mockRejectedValueOnce(new Error("selection refused by service"));
    useModelStore.setState({ byEngine: { claude: claudeModels }, loading: {}, errors: {} });
    render(<CrewProjectSetup projectId="p-app" />);
    const save = screen.getByRole("button", { name: "Save team setup" });
    await waitFor(() => expect(save).toBeEnabled());
    await screen.findByText("Choose effort/model");
    await waitFor(() => expect(screen.getByLabelText("Chief of Staff effort")).toHaveTextContent("Choose effort"));
    await user.click(screen.getByLabelText("Chief of Staff effort"));
    await user.click(screen.getByRole("option", { name: "High" }));
    await user.click(save);
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("selection refused by service");
    expect(alert).toHaveTextContent("Team setup profile was saved, but the selection change was not applied");
    expect(putProfile).toHaveBeenCalledOnce();
    expect(putSelection).toHaveBeenCalledOnce();
    expect(window.location.hash).toContain("/crew/setup");
  });

  it("persists a safe legacy migration once on load and then edits with the live v2 ids", async () => {
    const user = userEvent.setup();
    useModelStore.setState({ byEngine: { claude: claudeModels }, loading: {}, errors: {} });
    const legacyChief: BotSelectionView = {
      record: null,
      resolved: {
        provider: "claude",
        model: "sonnet-4.6",
        effort: "medium",
        options: {},
        ambiguous: false,
        from_record: false,
      },
    };
    vi.spyOn(channel, "getBotSelection").mockImplementation(async (_project, botId) =>
      botId === "chief" ? legacyChief : plainView("codex"),
    );
    const putSelection = vi.spyOn(channel, "putBotSelection").mockImplementation(
      async (_project, _botId, selection) => ({
        record: selection,
        resolved: {
          provider: selection.provider,
          model: selection.model,
          effort: selection.effort?.id,
          options: selection.options ?? {},
          ambiguous: false,
          from_record: true,
        },
      }),
    );

    render(<CrewProjectSetup projectId="p-app" />);
    await waitFor(() => expect(putSelection).toHaveBeenCalled());
    const chiefCall = putSelection.mock.calls.find((call) => call[1] === "chief");
    expect(chiefCall?.[2]).toMatchObject({
      version: 2,
      provider: "claude",
      model: "sonnet-4.6",
      effort: { id: "medium", label: "Medium" },
    });
    expect(chiefCall?.[2].legacy_original).toBeUndefined();
    expect(chiefCall?.[2].identity).toBeUndefined();

    const effort = screen.getByLabelText("Chief of Staff effort");
    await waitFor(() => expect(effort).toHaveTextContent("Medium"));
    await user.click(effort);
    expect(screen.getByRole("option", { name: "Ultracode" })).toBeVisible();
    expect(screen.queryByRole("option", { name: "Extra high" })).toBeNull();
  });

  it("migrates untouched legacy roles when a fresh proposal is saved", async () => {
    const user = userEvent.setup();
    useModelStore.setState({ byEngine: { claude: claudeModels }, loading: {}, errors: {} });
    // A fresh proposal has no selection views yet: the bots did not exist when the screen loaded.
    vi.spyOn(channel, "getBotSelection").mockRejectedValue(new Error("not found"));
    const putSelection = vi.spyOn(channel, "putBotSelection").mockImplementation(
      async (_project, _botId, selection) => ({
        record: selection,
        resolved: {
          provider: selection.provider,
          model: selection.model,
          effort: selection.effort?.id,
          options: selection.options ?? {},
          ambiguous: false,
          from_record: true,
        },
      }),
    );

    render(<CrewProjectSetup projectId="p-app" />);
    const save = screen.getByRole("button", { name: "Save team setup" });
    await waitFor(() => expect(save).toBeEnabled());
    await user.click(save);
    await waitFor(() => expect(window.location.hash).toBe("#/crew/team"));
    await waitFor(() => expect(putSelection).toHaveBeenCalled());
    const byBot = new Map(putSelection.mock.calls.map(([, botId, record]) => [botId, record]));
    expect(byBot.get("chief")).toMatchObject({
      version: 2,
      provider: "claude",
      model: "sonnet-4.6",
      effort: { id: "medium", label: "Medium" },
    });
    expect(byBot.get("review")).toMatchObject({
      version: 2,
      provider: "claude",
      model: "sonnet-4.6",
      effort: { id: "high", label: "High" },
    });
    for (const [, , record] of putSelection.mock.calls) {
      expect(record.identity).toBeUndefined();
      expect(record.legacy_original).toBeUndefined();
    }
  });
});
describe("Crew settings global default-roster selection", () => {
  let mock: ReturnType<typeof installMockFetch>;

  beforeEach(() => {
    mock = installMockFetch();
    mock.reset("crew");
    useCrewProfileWrites.setState(new Map(), true);
    useModelStore.setState({ byEngine: { claude: claudeModels }, loading: {}, errors: {} });
    useWorkspace.setState({
      projects: { data: [project], error: null, loading: false },
      engines: { data: [engine("claude", "Claude Code")], error: null, loading: false },
    });
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("only migrates a legacy global selection after leaving an unavailable project for All projects", async () => {
    const previous = useCrewProfiles.getState();
    const user = userEvent.setup();
    mock.setEngineModels("claude", claudeModels);
    const legacy: CrewRoleConfig = { ...role, effort: "Medium" };
    useCrewProfiles.setState({
      global: { ...previous.global, roles: [legacy] },
      hydrateGlobal: async () => {},
    });
    const read = vi.spyOn(channel, "getGlobalBotSelection").mockResolvedValue(plainView("claude"));
    const write = vi.spyOn(channel, "putGlobalBotSelection").mockResolvedValue(plainView("claude"));
    try {
      const view = render(<CrewSettingsPage projectId="missing" onProjectChange={() => view.rerender(<CrewSettingsPage />)} />);
      await waitFor(() => expect(read).toHaveBeenCalledWith("chief"));
      expect(screen.getByRole("alert")).toHaveTextContent("This project is unavailable");
      expect(write).not.toHaveBeenCalled();
      await user.click(screen.getByRole("button", { name: "Open All projects" }));
      await waitFor(() => expect(write).toHaveBeenCalledWith("chief", expect.objectContaining({ provider: "claude", model: "sonnet-4.6" })));
    } finally {
      useCrewProfiles.setState(previous, true);
      read.mockRestore();
      write.mockRestore();
    }
  });

  it("saves a global default-roster bot's effort as a v2 selection record", async () => {
    const user = userEvent.setup();
    vi.spyOn(channel, "getGlobalBotSelection").mockImplementation(async (botId) =>
      botId === "chief" ? ambiguousView : plainView("codex"),
    );
    const putGlobal = vi.spyOn(channel, "putGlobalBotSelection").mockImplementation(
      async (_botId, selection) => ({
        record: selection,
        resolved: {
          provider: selection.provider,
          model: selection.model,
          effort: selection.effort?.id,
          options: selection.options ?? {},
          ambiguous: false,
          from_record: true,
        },
      }),
    );

    render(<CrewSettingsPage />);
    await waitFor(() => expect(screen.getByText("Choose effort/model")).toBeVisible());
    await user.click(screen.getByLabelText("Effort for Chief of Staff"));
    await user.click(screen.getByRole("option", { name: "High" }));
    await waitFor(() => expect(putGlobal).toHaveBeenCalledOnce());
    const [botId, selection] = putGlobal.mock.calls[0]!;
    expect(botId).toBe("chief");
    expect(selection).toMatchObject({
      version: 2,
      provider: "claude",
      model: "sonnet-4.6",
      effort: { id: "high", label: "High" },
    });
    expect(screen.queryByText("Choose effort/model")).toBeNull();
  });

  it("keeps the legacy role unchanged when the v2 effort is refused", async () => {
    const user = userEvent.setup();
    vi.spyOn(channel, "getGlobalBotSelection").mockImplementation(async (botId) =>
      botId === "chief" ? ambiguousView : plainView("codex"),
    );
    const putGlobal = vi
      .spyOn(channel, "putGlobalBotSelection")
      .mockRejectedValueOnce(new Error("effort refused by service"));
    render(<CrewSettingsPage />);
    await waitFor(() => expect(screen.getByText("Choose effort/model")).toBeVisible());
    const before = useCrewProfiles.getState().global.roles.find((role) => role.id === "chief")?.effort;
    await user.click(screen.getByLabelText("Effort for Chief of Staff"));
    await user.click(screen.getByRole("option", { name: "High" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("effort refused by service");
    expect(useCrewProfiles.getState().global.roles.find((role) => role.id === "chief")?.effort).toBe(before);
    expect(screen.getByText("Choose effort/model")).toBeVisible();
    expect(putGlobal).toHaveBeenCalledOnce();
  });
});