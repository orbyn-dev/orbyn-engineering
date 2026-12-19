import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import type { EngineStatus, Project } from "../../../../api/types";
import { useModelStore } from "../../../../product/state/modelStore";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import * as channel from "../crewChannelApi";
import { CrewProjectSetup } from "../CrewProjectSetup";
import { toWireGlobalSettings, toWireProjectProfile } from "../crewProfileCodec";
import { DEFAULT_CREW_GLOBAL, DEFAULT_CREW_ROLES, useCrewProfiles } from "../crewProfileStore";

const project: Project = {
  id: "p-spec",
  name: "orbyn-spec",
  path: "/fixture/spec",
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

let mock: MockApi;

const withoutChief = () =>
  DEFAULT_CREW_ROLES.filter((role) => role.id !== "chief").map((role) => ({ ...role }));

const specialistProfile = () => ({
  projectId: "p-spec",
  status: "ready" as const,
  useGlobalDefaults: false,
  workMode: "isolated" as const,
  maxParallelBots: 3,
  checks: ["npm test"],
  roles: withoutChief(),
});

describe("CrewProjectSetup Chief of Staff restoration", () => {
  beforeEach(() => {
    mock = installMockFetch();
    window.location.hash = "#/crew/setup?project=p-spec";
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

  it("offers Chief of Staff once when absent, pre-fills the global Chief, prevents duplicates, and saves only on explicit confirm", async () => {
    const user = userEvent.setup();
    const globalWithCustomChief = {
      ...structuredClone(DEFAULT_CREW_GLOBAL),
      roles: DEFAULT_CREW_ROLES.map((role) =>
        role.id === "chief"
          ? {
              ...role,
              name: "Lead Chief",
              provider: "Codex",
              model: "gpt-5",
              effort: "High" as const,
              faceStyle: "cap_baby" as const,
            }
          : { ...role },
      ),
    };
    mock.crewChannel.handle("PUT", "/api/crew/settings", toWireGlobalSettings(globalWithCustomChief));

    const profile = {
      ...specialistProfile(),
      workMode: "parallel" as const,
      maxParallelBots: 2,
      checks: ["cargo test", "npm run lint"],
    };
    const wireProfile = toWireProjectProfile(profile, globalWithCustomChief);
    mock.crewChannel.handle("PUT", "/api/crew/projects/p-spec/profile", wireProfile);

    const putSpy = vi.spyOn(channel, "putProjectCrewProfile");
    render(<CrewProjectSetup projectId="p-spec" />);
    await waitFor(() => expect(screen.getByRole("button", { name: "Save team setup" })).toBeEnabled());

    await user.click(screen.getByRole("button", { name: "New role type" }));
    expect(screen.getAllByRole("option", { name: "Chief of Staff" })).toHaveLength(1);
    await user.click(screen.getByRole("option", { name: "Chief of Staff" }));
    await user.click(screen.getByRole("button", { name: "+ Add role" }));

    expect(putSpy).not.toHaveBeenCalled();
    expect(screen.getByRole("textbox", { name: "Role name for Lead Chief" })).toHaveValue("Lead Chief");
    expect(screen.getByRole("button", { name: "Lead Chief model" })).toHaveAttribute("data-provider", "Codex");
    expect(screen.getByRole("button", { name: "Lead Chief model" })).toHaveAttribute("data-model", "gpt-5");
    expect(screen.getByLabelText("Lead Chief effort")).toHaveTextContent("High");
    expect(screen.getByLabelText("Enable Lead Chief")).toBeChecked();

    // Prevent duplicate Chief entries: the option disappears once the reserved chief ID is present.
    await user.click(screen.getByRole("button", { name: "New role type" }));
    expect(screen.queryByRole("option", { name: "Chief of Staff" })).toBeNull();
    await user.keyboard("{Escape}");

    await user.click(screen.getByRole("button", { name: "Save team setup" }));
    await waitFor(() => expect(putSpy).toHaveBeenCalledOnce());

    const payload = putSpy.mock.calls[0]![1];
    expect(payload.work_mode).toBe("parallel");
    expect(payload.max_parallel_bots).toBe(2);
    expect(payload.checks).toEqual(["cargo test", "npm run lint"]);
    expect(payload.roster.filter((bot) => bot.id === "chief")).toHaveLength(1);
    expect(payload.roster).toContainEqual(expect.objectContaining({
      id: "chief",
      name: "Lead Chief",
      role: "architect",
      face_style: "cap_baby",
      provider: "codex",
      model: "gpt-5",
      effort: "high",
      worktree_isolated: false,
      enabled: true,
    }));
    for (const original of wireProfile.roster) {
      expect(payload.roster).toContainEqual(expect.objectContaining({
        id: original.id,
        name: original.name,
        role: original.role,
        provider: original.provider,
        model: original.model,
        effort: original.effort,
        worktree_isolated: original.worktree_isolated,
        enabled: original.enabled,
      }));
    }
  });

  it("discards unconfirmed Chief addition on Cancel and omits Chief of Staff when the reserved chief ID already exists", async () => {
    const user = userEvent.setup();
    const profile = {
      ...specialistProfile(),
      workMode: "isolated" as const,
      maxParallelBots: 3,
      checks: ["npm test"],
    };
    mock.crewChannel.handle("PUT", "/api/crew/projects/p-spec/profile", toWireProjectProfile(profile, DEFAULT_CREW_GLOBAL));
    const putSpy = vi.spyOn(channel, "putProjectCrewProfile");

    const first = render(<CrewProjectSetup projectId="p-spec" />);
    await waitFor(() => expect(screen.getByRole("button", { name: "Save team setup" })).toBeEnabled());
    await user.click(screen.getByRole("button", { name: "New role type" }));
    await user.click(screen.getByRole("option", { name: "Chief of Staff" }));
    await user.click(screen.getByRole("button", { name: "+ Add role" }));
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(putSpy).not.toHaveBeenCalled();
    const afterCancel = mock.crewChannel.handle("GET", "/api/crew/projects/p-spec/profile")?.body as { roster: Array<{ id: string }> };
    expect(afterCancel.roster.some((bot) => bot.id === "chief")).toBe(false);
    first.unmount();

    const withDisabledChief = {
      ...profile,
      roles: DEFAULT_CREW_ROLES.map((role) => (role.id === "chief" ? { ...role, enabled: false } : { ...role })),
    };
    mock.crewChannel.handle("PUT", "/api/crew/projects/p-spec/profile", toWireProjectProfile(withDisabledChief, DEFAULT_CREW_GLOBAL));
    render(<CrewProjectSetup projectId="p-spec" />);
    await waitFor(() => expect(screen.getByRole("button", { name: "Save team setup" })).toBeEnabled());
    await user.click(screen.getByRole("button", { name: "New role type" }));
    const listbox = screen.getByRole("listbox");
    expect(within(listbox).queryByRole("option", { name: "Chief of Staff" })).toBeNull();
  });

  it("falls back to the installed provider defaults when the global roster has no Chief", async () => {
    const user = userEvent.setup();
    const globalWithoutChief = {
      ...structuredClone(DEFAULT_CREW_GLOBAL),
      roles: withoutChief(),
    };
    mock.crewChannel.handle("PUT", "/api/crew/settings", toWireGlobalSettings(globalWithoutChief));
    const profile = specialistProfile();
    mock.crewChannel.handle("PUT", "/api/crew/projects/p-spec/profile", toWireProjectProfile(profile, globalWithoutChief));
    const putSpy = vi.spyOn(channel, "putProjectCrewProfile");

    render(<CrewProjectSetup projectId="p-spec" />);
    await waitFor(() => expect(screen.getByRole("button", { name: "Save team setup" })).toBeEnabled());
    await user.click(screen.getByRole("button", { name: "New role type" }));
    await user.click(screen.getByRole("option", { name: "Chief of Staff" }));
    await user.click(screen.getByRole("button", { name: "+ Add role" }));

    expect(putSpy).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "Chief of Staff model" })).toHaveAttribute("data-provider", "Claude SDK");
    expect(screen.getByRole("button", { name: "Chief of Staff model" })).toHaveAttribute("data-model", "default");
    expect(screen.getByLabelText("Chief of Staff effort")).toHaveTextContent("Default");
    expect(screen.getByLabelText("Enable Chief of Staff")).toBeChecked();

    await user.click(screen.getByRole("button", { name: "Save team setup" }));
    await waitFor(() => expect(putSpy).toHaveBeenCalledOnce());
    expect(putSpy.mock.calls[0]![1].roster).toContainEqual(expect.objectContaining({
      id: "chief",
      role: "architect",
      provider: "claude",
      model: "default",
      effort: "default",
      worktree_isolated: false,
      enabled: true,
    }));
  });

  it("keeps the configured global Chief provider when that provider is not installed", async () => {
    const user = userEvent.setup();
    const globalWithUninstalledChief = {
      ...structuredClone(DEFAULT_CREW_GLOBAL),
      roles: DEFAULT_CREW_ROLES.map((role) =>
        role.id === "chief"
          ? { ...role, provider: "Gemini CLI", model: "gemini-2.5-pro", effort: "Low" as const }
          : { ...role },
      ),
    };
    mock.crewChannel.handle("PUT", "/api/crew/settings", toWireGlobalSettings(globalWithUninstalledChief));
    const profile = specialistProfile();
    mock.crewChannel.handle("PUT", "/api/crew/projects/p-spec/profile", toWireProjectProfile(profile, globalWithUninstalledChief));
    const putSpy = vi.spyOn(channel, "putProjectCrewProfile");

    render(<CrewProjectSetup projectId="p-spec" />);
    await waitFor(() => expect(screen.getByRole("button", { name: "Save team setup" })).toBeEnabled());
    await user.click(screen.getByRole("button", { name: "New role type" }));
    await user.click(screen.getByRole("option", { name: "Chief of Staff" }));
    await user.click(screen.getByRole("button", { name: "+ Add role" }));

    expect(putSpy).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "Chief of Staff model" })).toHaveAttribute("data-provider", "Gemini CLI");
    expect(screen.getByRole("button", { name: "Chief of Staff model" })).toHaveAttribute("data-model", "gemini-2.5-pro");
    expect(screen.getByLabelText("Chief of Staff effort")).toHaveTextContent("Low");

    await user.click(screen.getByRole("button", { name: "Save team setup" }));
    await waitFor(() => expect(putSpy).toHaveBeenCalledOnce());
    expect(putSpy.mock.calls[0]![1].roster).toContainEqual(expect.objectContaining({
      id: "chief",
      provider: "gemini",
      model: "gemini-2.5-pro",
      effort: "low",
    }));
  });
});
