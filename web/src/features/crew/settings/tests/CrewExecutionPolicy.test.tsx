import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import type { Project } from "../../../../api/types";
import type { CrewExecutionPolicy } from "../../../../generated/CrewExecutionPolicy";
import type { ProjectCrewProfile as WireProjectCrewProfile } from "../../../../generated/ProjectCrewProfile";
import { useModelStore } from "../../../../product/state/modelStore";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { toWireGlobalSettings, toWireProjectProfile } from "../../home/crewProfileCodec";
import * as channel from "../../home/crewChannelApi";
import { buildDefaultProjectProfile, DEFAULT_CREW_GLOBAL, useCrewProfiles } from "../../home/crewProfileStore";
import type { ProjectCrewProfile } from "../../home/crewProfileTypes";
import { continuousExecutionPolicy } from "../../home/execution/crewExecutionPolicy";
import { auditA11y } from "../../shared/a11yAudit.test-support";
import { CrewSettingsPage } from "../CrewSettingsPage";

const GLOBAL = { ...DEFAULT_CREW_GLOBAL, turnLimit: 20 };
const UNKNOWN_POLICY = { version: 2, mode: "adaptive" } as CrewExecutionPolicy;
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

const seedProject = (overrides: Partial<ProjectCrewProfile> = {}, raw?: (wire: WireProjectCrewProfile) => void): ProjectCrewProfile => {
  const profile = {
    ...buildDefaultProjectProfile("p-app", GLOBAL, "ready"),
    executionPolicy: continuousExecutionPolicy(),
    ...overrides,
  };
  const wire = toWireProjectProfile(profile, GLOBAL);
  raw?.(wire);
  mock.crewChannel.handle("PUT", "/api/crew/projects/p-app/profile", wire);
  return profile;
};

const seedLegacyProject = (turnBudget = 20, overrides: Partial<ProjectCrewProfile> = {}) =>
  seedProject(overrides, (wire) => {
    delete wire.execution_policy;
    delete wire.chief_wake_ceiling;
    wire.turn_budget = turnBudget;
  });

async function openProject(user: ReturnType<typeof userEvent.setup>, name = "Atlas") {
  const view = render(<CrewSettingsPage />);
  await waitFor(() => expect(useCrewProfiles.getState().projects["p-app"]).toBeDefined());
  const scopeBar = screen.getByRole("region", { name: "Settings scope" });
  await user.click(within(scopeBar).getByRole("button", { name: "Applying settings for" }));
  await user.click(screen.getByRole("option", { name }));
  await waitFor(() => expect(within(scopeBar).getByRole("button", { name: "Applying settings for" })).toHaveTextContent(name));
  return view;
}

const policyPUT = () =>
  vi.spyOn(channel, "putProjectCrewProfile").mockImplementation(async (_projectId, body) => ({
    ...body,
    project_id: "p-app",
    updated_at: null,
  }) as WireProjectCrewProfile);

beforeEach(() => {
  mock = installMockFetch();
  mock.reset("crew");
  mock.crewChannel.handle("PUT", "/api/crew/settings", toWireGlobalSettings(GLOBAL));
  useCrewProfiles.setState({
    global: { ...GLOBAL, roles: GLOBAL.roles.map((role) => ({ ...role })) },
    projects: {},
  });
  useModelStore.setState({ byEngine: {}, loading: {}, errors: {} });
  useWorkspace.setState({
    projects: {
      data: [makeProject("p-app", "Atlas"), makeProject("p-web", "orbyn-web")],
      error: null,
      loading: false,
    },
    engines: { data: [], error: null, loading: false },
  });
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("Settings › Crew continuous-only safety limits", () => {
  it("renders no Finite controls, radio groups, or per-task turn limit on global or project scope", async () => {
    const user = userEvent.setup();
    seedProject();
    const { container, unmount } = render(<CrewSettingsPage />);
    await waitFor(() => expect(useCrewProfiles.getState().projects["p-app"]).toBeDefined());
    expect(container.textContent).not.toMatch(/\bFinite\b/i);
    expect(document.getElementById("crew-execution-policy")).toBeNull();
    expect(document.getElementById("crew-turn-limit-per-task")).toBeNull();
    expect(screen.queryByRole("radiogroup", { name: "Execution policy" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Advanced" }));
    expect(document.getElementById("crew-turn-limit-per-task")).toBeNull();
    expect(screen.getByRole("group", { name: "Max parallel bots" })).toBeVisible();
    expect(auditA11y(container)).toEqual([]);
    unmount();

    const projectView = await openProject(user);
    await waitFor(() => expect(screen.getByRole("button", { name: "Save team setup" })).toBeEnabled());
    expect(projectView.container.textContent).not.toMatch(/\bFinite\b/i);
    expect(document.getElementById("crew-execution-policy")).toBeNull();
    expect(document.getElementById("crew-turn-limit-per-task")).toBeNull();
    expect(screen.queryByRole("radiogroup", { name: "Execution policy" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Reset to global defaults" })).toBeNull();
    expect(screen.getByRole("group", { name: "Chief wake ceiling" })).toHaveTextContent("20");
    expect(auditA11y(projectView.container)).toEqual([]);
  });

  it("exposes Chief wake ceiling for project scope and saves updates continuously on Save team setup", async () => {
    const user = userEvent.setup();
    seedProject();
    const { container } = await openProject(user);
    await waitFor(() => expect(screen.getByRole("button", { name: "Save team setup" })).toBeEnabled());
    const put = policyPUT();
    await user.click(screen.getByRole("button", { name: "Increase Chief wake ceiling" }));
    await user.click(screen.getByRole("button", { name: "Save team setup" }));
    await waitFor(() => expect(put).toHaveBeenCalledTimes(1));
    const body = put.mock.calls[0]![1];
    expect(body.execution_policy).toEqual({ version: 1, mode: "continuous" });
    expect(body.chief_wake_ceiling).toBe(21);
    expect(screen.getByRole("group", { name: "Chief wake ceiling" })).toHaveTextContent("21");
    expect(container.textContent).not.toMatch(/\bFinite\b/i);
  });

  it("preserves legacy wake ceiling fallback and pins it on first save", async () => {
    const user = userEvent.setup();
    seedLegacyProject(35);
    const { container } = await openProject(user);
    await waitFor(() => expect(screen.getByRole("button", { name: "Save team setup" })).toBeEnabled());
    expect(screen.getByRole("group", { name: "Chief wake ceiling" })).toHaveTextContent("35");
    expect(container.textContent).not.toMatch(/\bFinite\b/i);
    const put = policyPUT();
    await user.click(screen.getByRole("button", { name: "Increase Chief wake ceiling" }));
    await user.click(screen.getByRole("button", { name: "Save team setup" }));
    await waitFor(() => expect(put).toHaveBeenCalledTimes(1));
    expect(put.mock.calls[0]![1].chief_wake_ceiling).toBe(36);
  });

  it("resets a ceiling override back to global defaults directly without a Continuous confirm dialog", async () => {
    const user = userEvent.setup();
    seedProject({ chiefWakeCeiling: 31, maxParallelBots: 2 });
    await openProject(user);
    await waitFor(() => expect(screen.getByRole("button", { name: "Save team setup" })).toBeEnabled());
    const serverDefault = toWireProjectProfile(buildDefaultProjectProfile("p-app", GLOBAL, "unconfigured"), GLOBAL);
    const del = vi.spyOn(channel, "deleteProjectCrewProfile").mockResolvedValue(serverDefault);
    await user.click(screen.getByRole("button", { name: "Reset to global defaults" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    await waitFor(() => expect(del).toHaveBeenCalledTimes(1));
    expect(useCrewProfiles.getState().projects["p-app"]?.chiefWakeCeiling).toBe(20);
    expect(useCrewProfiles.getState().projects["p-app"]?.useGlobalDefaults).toBe(true);
  });

  it("preserves an unknown future policy silently when saving wake ceiling", async () => {
    const user = userEvent.setup();
    seedProject({}, (wire) => {
      wire.execution_policy = UNKNOWN_POLICY;
      wire.chief_wake_ceiling = 20;
    });
    await openProject(user);
    await waitFor(() => expect(screen.getByRole("button", { name: "Save team setup" })).toBeEnabled());
    const put = vi.spyOn(channel, "putProjectCrewProfile").mockImplementation(async (_projectId, body) => ({
      ...body,
      project_id: "p-app",
      execution_policy: UNKNOWN_POLICY,
    }) as WireProjectCrewProfile);
    await user.click(screen.getByRole("button", { name: "Increase Chief wake ceiling" }));
    await user.click(screen.getByRole("button", { name: "Save team setup" }));
    await waitFor(() => expect(put).toHaveBeenCalledTimes(1));
    expect("execution_policy" in put.mock.calls[0]![1]).toBe(false);
    expect(put.mock.calls[0]![1].chief_wake_ceiling).toBe(21);
  });
});
