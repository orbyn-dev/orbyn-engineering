import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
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
import { continuousExecutionPolicy, finiteExecutionPolicy } from "../../home/execution/crewExecutionPolicy";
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
  // Most card tests exercise an explicit saved Finite policy; the new-project Continuous
  // default has its own test below. An explicit finite is a project override under the new default.
  const profile = {
    ...buildDefaultProjectProfile("p-app", GLOBAL, "ready"),
    executionPolicy: finiteExecutionPolicy(),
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

const seedUnknownProject = (overrides: Partial<ProjectCrewProfile> = {}) =>
  seedProject(overrides, (wire) => {
    wire.execution_policy = UNKNOWN_POLICY;
    wire.chief_wake_ceiling = 20;
  });

async function openProject(user: ReturnType<typeof userEvent.setup>, name = "Atlas") {
  const view = render(<CrewSettingsPage />);
  await waitFor(() => expect(useCrewProfiles.getState().projects["p-app"]).toBeDefined());
  const scopeBar = screen.getByRole("region", { name: "Settings scope" });
  await user.click(within(scopeBar).getByRole("button", { name: "Applying settings for" }));
  await user.click(screen.getByRole("option", { name }));
  await screen.findByRole("region", { name: "Execution policy & wake limit" });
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

describe("Settings › Crew execution policy (Pass 641)", () => {
  it("new-project default Continuous: follows global defaults with no Reset and shows the default copy", async () => {
    const user = userEvent.setup();
    seedProject({ executionPolicy: continuousExecutionPolicy() });
    const { container } = await openProject(user);
    expect(useCrewProfiles.getState().projects["p-app"]?.useGlobalDefaults).toBe(true);
    const card = screen.getByRole("region", { name: "Execution policy & wake limit" });
    expect(within(card).getByText("Continuous · default")).toBeVisible();
    expect(within(card).getByRole("radio", { name: /^Continuous/ })).toBeChecked();
    expect(within(card).getByText("Bots keep working while steps make progress, past the saved turn limit, until you stop them or a provider, budget or permission limit stops them.")).toBeVisible();
    expect(within(card).getByText("Continuous is saved for Atlas only. New projects start Continuous; existing projects keep their saved policy.")).toBeVisible();
    expect(within(card).getByRole("group", { name: "Chief wake ceiling" })).toHaveTextContent("20");
    expect(within(card).getByRole("button", { name: "Turn limit per task" })).toHaveTextContent("20 turns");
    expect(screen.queryByRole("button", { name: "Reset to global defaults" })).toBeNull();
    expect(screen.getByText("Using global defaults for Atlas")).toBeVisible();
    expect(auditA11y(container)).toEqual([]);
  });

  it("project explicit Finite: card copy, stepper, turn limit beside policy, and Advanced delegation", async () => {
    const user = userEvent.setup();
    seedProject();
    const { container } = await openProject(user);
    expect(useCrewProfiles.getState().projects["p-app"]?.useGlobalDefaults).toBe(false);
    expect(within(screen.getByRole("region", { name: "Settings scope" })).getByText("Project override")).toBeVisible();
    const card = screen.getByRole("region", { name: "Execution policy & wake limit" });
    expect(within(card).getByText("Finite · saved for Atlas")).toBeVisible();
    expect(within(card).getByText("Choose whether bots stop at the turn limit or may keep working while steps make progress. New projects start Continuous and can incur charges; Finite pauses at the turn limit.")).toBeVisible();
    const finite = within(card).getByRole("radio", { name: /^Finite/ });
    const continuous = within(card).getByRole("radio", { name: /^Continuous/ });
    expect(finite).toBeChecked();
    expect(continuous).not.toBeChecked();
    expect(within(card).getByText("Keep working past the turn limit while steps make progress. Continuous work can incur charges until you stop it or a provider or budget limit stops it.")).toBeVisible();
    expect(within(card).getByText("Finite is saved for this project.")).toBeVisible();
    expect(within(card).getByText(/New projects start Continuous with a 20-wake ceiling\. Existing projects keep their saved policy and turn limit\./)).toBeVisible();
    expect(within(card).getByText("Chief wake ceiling")).toBeVisible();
    expect(within(card).getByText(/How many automatic Chief-of-Staff wakes in a row are allowed before it pauses and asks you\. Separate from the turn limit\./)).toBeVisible();
    expect(within(card).getByRole("button", { name: "Decrease Chief wake ceiling" })).toBeEnabled();
    expect(within(card).getByRole("group", { name: "Chief wake ceiling" })).toHaveTextContent("20");
    expect(within(card).getByText("wakes")).toBeVisible();
    expect(within(card).getByRole("button", { name: "Turn limit per task" })).toHaveTextContent("20 turns");
    expect(within(card).getByText("Pause and ask you before a bot runs past this limit. Used while Finite.")).toBeVisible();
    expect(within(card).getByText("Execution policy and wake ceiling are saved for Atlas. Other projects keep their own; global defaults don’t set them.")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Advanced" }));
    expect(screen.getByText("Concurrency, worktree cleanup, and delegation depth")).toBeVisible();
    expect(screen.getByRole("group", { name: "Max parallel bots" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Clean up bot worktrees" })).toBeVisible();
    expect(screen.getByText("1 level (Chief of Staff only)")).toBeVisible();
    expect(screen.getByText("Workers finish their assigned slice and never spawn nested teams.")).toBeVisible();
    const advanced = document.getElementById("crew-advanced")!;
    expect(advanced.querySelector("#crew-turn-limit-per-task")).toBeNull();
    expect(advanced.contains(screen.getByRole("button", { name: "Turn limit per task" }))).toBe(false);
    expect(auditA11y(container)).toEqual([]);
  });

  it("global scope: read-only policy note above Basics/template, global turn limit stays in Advanced, no policy controls", async () => {
    const user = userEvent.setup();
    const { container } = render(<CrewSettingsPage />);
    await waitFor(() => expect(useCrewProfiles.getState().projects["p-app"]).toBeDefined());
    const note = screen.getByRole("region", { name: "Execution policy & wake limit" });
    expect(within(note).getByText("Set per project")).toBeVisible();
    expect(within(note).getByText("Execution policy and Chief wake ceiling are saved for each project, not in the global defaults. Select a project under “Applying settings for” to choose Finite or Continuous and set its wake ceiling.")).toBeVisible();
    expect(within(note).getByText("New projects start Continuous with a 20-wake ceiling. Existing projects keep their saved policy and turn limit.")).toBeVisible();
    expect(screen.queryByRole("radiogroup", { name: "Execution policy" })).toBeNull();
    expect(screen.queryByRole("group", { name: "Chief wake ceiling" })).toBeNull();
    expect(within(note).queryByRole("link")).toBeNull();
    const details = note.querySelector("details")!;
    expect(details).not.toBeNull();
    expect(details.open).toBe(false);
    const summary = within(note).getByText("Execution policy examples");
    expect(summary.tagName).toBe("SUMMARY");
    summary.focus();
    expect(summary).toHaveFocus();
    await user.click(summary);
    expect(details.open).toBe(true);
    expect(within(note).getByText("Pause and ask you before a bot runs past its turn limit.")).toBeVisible();
    expect(within(note).getByText("Keep working past the turn limit while steps make progress. Continuous work can incur charges until you stop it or a provider or budget limit stops it.")).toBeVisible();
    expect(within(note).getByText("Execution policy and Chief wake ceiling are saved for each project, not in the global defaults.", { selector: "p" })).toBeVisible();
    expect(within(note).queryByRole("radio")).toBeNull();
    expect(within(note).queryByRole("group", { name: "Chief wake ceiling" })).toBeNull();
    expect(screen.getByText("Default mode for new threads")).toBeVisible();
    expect(note.compareDocumentPosition(screen.getByRole("heading", { name: "Default team template" })) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Advanced" }));
    expect(screen.getByText("Concurrency, turn limits, worktree cleanup, and delegation depth")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Turn limit per task" }));
    await user.click(screen.getByRole("option", { name: "60 turns" }));
    expect(useCrewProfiles.getState().global.turnLimit).toBe(60);
    expect(screen.getByText("1 level (Chief of Staff only)")).toBeVisible();
    expect(auditA11y(container)).toEqual([]);
  });

  it("choosing Continuous opens the confirm dialog; Keep Finite and Escape do not save; Turn on Continuous saves the policy", async () => {
    const user = userEvent.setup();
    seedProject();
    await openProject(user);
    const put = policyPUT();
    const continuous = screen.getByRole("radio", { name: /^Continuous/ });
    await user.click(continuous);
    let dialog = screen.getByRole("dialog", { name: "Turn on continuous execution?" });
    expect(put).not.toHaveBeenCalled();
    expect(screen.getByRole("radio", { name: /^Finite/ })).toBeChecked();
    expect(screen.getByRole("radio", { name: /^Continuous/ })).not.toBeChecked();
    expect(within(dialog).getByText("Bots can keep working past the 20-turn limit while steps make progress. Continuous work can incur charges until you stop it or a provider or budget limit stops it.")).toBeVisible();
    expect(within(dialog).getByText("The saved turn limit (20 turns) is kept for when you switch back to Finite. The 20-wake ceiling still applies.")).toBeVisible();
    expect(within(dialog).getByText("Stop always ends the active run; recorded changes, checks and receipts are kept.")).toBeVisible();
    const keep = within(dialog).getByRole("button", { name: "Keep Finite" });
    const turnOn = within(dialog).getByRole("button", { name: "Turn on Continuous" });
    expect(keep).toHaveClass("btn-primary");
    expect(keep).toHaveFocus();
    expect(turnOn).toHaveClass("btn-secondary");
    // Escape is the dialog's cancel event in a browser; jsdom needs it dispatched explicitly.
    fireEvent(dialog, new Event("cancel", { cancelable: true }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Turn on continuous execution?" })).toBeNull());
    expect(put).not.toHaveBeenCalled();
    expect(screen.getByRole("radio", { name: /^Finite/ })).toBeChecked();
    await waitFor(() => expect(screen.getByRole("radio", { name: /^Continuous/ })).toHaveFocus());
    await user.click(screen.getByRole("radio", { name: /^Continuous/ }));
    dialog = screen.getByRole("dialog", { name: "Turn on continuous execution?" });
    await user.click(within(dialog).getByRole("button", { name: "Keep Finite" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Turn on continuous execution?" })).toBeNull());
    expect(put).not.toHaveBeenCalled();
    await user.click(screen.getByRole("radio", { name: /^Continuous/ }));
    dialog = screen.getByRole("dialog", { name: "Turn on continuous execution?" });
    await user.click(within(dialog).getByRole("button", { name: "Turn on Continuous" }));
    await waitFor(() => expect(put).toHaveBeenCalledTimes(1));
    const body = put.mock.calls[0]![1];
    expect(body.execution_policy).toEqual({ version: 1, mode: "continuous" });
    expect(body.turn_budget).toBe(20);
    expect(body.chief_wake_ceiling).toBe(20);
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Turn on continuous execution?" })).toBeNull());
    const card = screen.getByRole("region", { name: "Execution policy & wake limit" });
    expect(within(card).getByText("Continuous · default")).toBeVisible();
    expect(within(card).getByRole("radio", { name: /^Continuous/ })).toBeChecked();
    expect(within(card).getByText("Continuous can incur charges")).toBeVisible();
    expect(within(card).getByText("Bots keep working past the saved turn limit while steps make progress. Continuous can keep running until you stop it or a provider, budget or permission limit stops it. Stop always ends the active run; recorded changes, checks and receipts are kept.")).toBeVisible();
    expect(within(card).getByText("How many automatic Chief-of-Staff wakes in a row are allowed before it pauses and asks you. Still applies while Continuous.")).toBeVisible();
    expect(within(card).getByText("Saved for when this project switches back to Finite. Not used while Continuous.")).toBeVisible();
    expect(within(card).getByText("Continuous is saved for Atlas only. New projects start Continuous; existing projects keep their saved policy.")).toBeVisible();
    expect(within(card).getByRole("button", { name: "Turn limit per task" })).toHaveTextContent("20 turns");
  });

  it("saved Continuous shows its warning and switching back to Finite saves Finite without a confirm dialog", async () => {
    const user = userEvent.setup();
    seedProject({ executionPolicy: { version: 1, mode: "continuous" } });
    await openProject(user);
    const card = screen.getByRole("region", { name: "Execution policy & wake limit" });
    expect(within(card).getByText("Continuous · default")).toBeVisible();
    expect(within(card).getByRole("radio", { name: /^Continuous/ })).toBeChecked();
    expect(within(card).getByText("Bots keep working while steps make progress, past the saved turn limit, until you stop them or a provider, budget or permission limit stops them.")).toBeVisible();
    const put = policyPUT();
    await user.click(within(card).getByRole("radio", { name: /^Finite/ }));
    await waitFor(() => expect(put).toHaveBeenCalledTimes(1));
    expect(screen.queryByRole("dialog")).toBeNull();
    const body = put.mock.calls[0]![1];
    expect(body.execution_policy).toEqual({ version: 1, mode: "finite" });
    expect(body.turn_budget).toBe(20);
    expect(body.chief_wake_ceiling).toBe(20);
    await waitFor(() => expect(within(card).getByText("Finite · saved for Atlas")).toBeVisible());
    expect(within(card).getByRole("radio", { name: /^Finite/ })).toBeChecked();
  });

  it("legacy: stays Finite with the saved limit as ceiling; saving a new turn limit pins the pre-edit 20 ceiling", async () => {
    const user = userEvent.setup();
    seedLegacyProject(20);
    await openProject(user);
    expect(useCrewProfiles.getState().projects["p-app"]?.useGlobalDefaults).toBe(true);
    const card = screen.getByRole("region", { name: "Execution policy & wake limit" });
    expect(within(card).getByText("Existing project · legacy limits")).toBeVisible();
    expect(within(card).getByText("This project has no saved execution policy or separate wake ceiling. It stays Finite with its saved turn limit.")).toBeVisible();
    expect(within(card).getByRole("radio", { name: /^Finite/ })).toBeChecked();
    expect(within(card).getByText("Existing limits are kept")).toBeVisible();
    expect(within(card).getByText("Your saved turn limit is the effective wake ceiling until you save. Saving pins the wake ceiling separately; later turn-limit changes won’t move it.")).toBeVisible();
    expect(within(card).getByText("Kept from saved turn limit")).toBeVisible();
    expect(within(card).getByText("Kept from your saved 20-turn limit. Saving sets a separate ceiling; later turn-limit changes won’t move it.")).toBeVisible();
    expect(within(card).getByText("Saved turn limit; the existing value is kept.")).toBeVisible();
    expect(within(card).getByText("Existing projects without a saved policy stay Finite. Nothing is raised or rewritten silently.")).toBeVisible();
    const put = policyPUT();
    put.mockImplementation(async (_projectId, body) => ({ ...body, project_id: "p-app", execution_policy: { version: 1, mode: "finite" } }) as WireProjectCrewProfile);
    await user.click(within(card).getByRole("button", { name: "Turn limit per task" }));
    await user.click(screen.getByRole("option", { name: "60 turns" }));
    await waitFor(() => expect(put).toHaveBeenCalledTimes(1));
    const body = put.mock.calls[0]![1];
    expect(body.turn_budget).toBe(60);
    expect(body.chief_wake_ceiling).toBe(20);
    expect("execution_policy" in body).toBe(false);
    await waitFor(() => expect(within(card).getByText("Finite · saved for Atlas")).toBeVisible());
    expect(within(card).getByRole("group", { name: "Chief wake ceiling" })).toHaveTextContent("20");
    expect(within(card).getByRole("button", { name: "Turn limit per task" })).toHaveTextContent("60 turns");
    expect(within(card).queryByText("Kept from saved turn limit")).toBeNull();
  });

  it("unknown policy: read-only radios, alert copy, no reset, and saving other settings omits the stored policy", async () => {
    const user = userEvent.setup();
    seedUnknownProject();
    await openProject(user);
    expect(useCrewProfiles.getState().projects["p-app"]?.useGlobalDefaults).toBe(false);
    expect(screen.getByRole("region", { name: "Settings scope" })).toHaveTextContent("Project override");
    expect(screen.queryByText("Using global defaults for Atlas")).toBeNull();
    const card = screen.getByRole("region", { name: "Execution policy & wake limit" });
    expect(within(card).getByText("Policy not supported · read-only")).toBeVisible();
    expect(within(card).getByText("This project’s saved execution policy is newer than this build. The policy controls are read-only; the saved policy is kept and other settings still save.")).toBeVisible();
    const finite = within(card).getByRole("radio", { name: /^Finite/ });
    const continuous = within(card).getByRole("radio", { name: /^Continuous/ });
    expect(finite).toBeDisabled();
    expect(continuous).toBeDisabled();
    expect(finite).not.toBeChecked();
    expect(continuous).not.toBeChecked();
    expect(within(card).getByRole("radiogroup", { name: "Execution policy" })).toHaveAttribute("aria-disabled", "true");
    expect(within(card).getByText("Saved policy")).toBeVisible();
    expect(within(card).getByText("Version 2 · mode not supported")).toBeVisible();
    const alert = within(card).getByRole("alert");
    expect(alert).toHaveTextContent("This project uses execution policy version 2, which this build doesn’t support.");
    expect(alert).toHaveTextContent("Running as Finite for safety. The saved policy is kept, and other settings still save; the saved policy is not sent when you change other settings. Update Orbyn to change this project’s execution policy.");
    expect(within(card).getByText("No silent downgrade: there is no switch to Finite here; the saved version 2 policy stays stored.")).toBeVisible();
    expect(within(card).getByRole("link", { name: "Open app updates" })).toHaveAttribute("href", "#/settings/maintenance");
    expect(screen.queryByRole("button", { name: "Reset to global defaults" })).toBeNull();
    expect(screen.getByText("Saved for Atlas only")).toBeVisible();
    const put = vi.spyOn(channel, "putProjectCrewProfile").mockImplementation(async (_projectId, body) => ({
      ...body,
      project_id: "p-app",
      execution_policy: UNKNOWN_POLICY,
    }) as WireProjectCrewProfile);
    await user.click(within(card).getByRole("button", { name: "Increase Chief wake ceiling" }));
    await waitFor(() => expect(put).toHaveBeenCalledTimes(1));
    const first = put.mock.calls[0]![1];
    expect("execution_policy" in first).toBe(false);
    expect(first.chief_wake_ceiling).toBe(21);
    expect(first.turn_budget).toBe(20);
    await waitFor(() => expect(useCrewProfiles.getState().projects["p-app"]?.chiefWakeCeiling).toBe(21));
    expect(useCrewProfiles.getState().projects["p-app"]?.executionPolicy).toEqual(UNKNOWN_POLICY);
    expect(within(card).getByText("Policy not supported · read-only")).toBeVisible();
    await user.click(within(card).getByRole("button", { name: "Turn limit per task" }));
    await user.click(screen.getByRole("option", { name: "40 turns" }));
    await waitFor(() => expect(put).toHaveBeenCalledTimes(2));
    const second = put.mock.calls[1]![1];
    expect("execution_policy" in second).toBe(false);
    expect(second.turn_budget).toBe(40);
    expect(second.chief_wake_ceiling).toBe(21);
    await waitFor(() => expect(useCrewProfiles.getState().projects["p-app"]?.turnLimit).toBe(40));
    expect(useCrewProfiles.getState().projects["p-app"]?.executionPolicy).toEqual(UNKNOWN_POLICY);
    expect(within(card).getByText("Policy not supported · read-only")).toBeVisible();
    expect(within(card).getByRole("radio", { name: /^Finite/ })).toBeDisabled();
    expect(screen.queryByRole("button", { name: "Reset to global defaults" })).toBeNull();
  });

  it("a continuous policy with the default ceiling reloads as the new-project default, not an override", async () => {
    const user = userEvent.setup();
    seedProject({ executionPolicy: { version: 1, mode: "continuous" } });
    const { container } = await openProject(user);
    const scopeBar = screen.getByRole("region", { name: "Settings scope" });
    expect(useCrewProfiles.getState().projects["p-app"]?.useGlobalDefaults).toBe(true);
    expect(within(scopeBar).getByText("Using global defaults")).toBeVisible();
    expect(within(scopeBar).queryByRole("button", { name: "Reset to global defaults" })).toBeNull();
    expect(within(container).getByText("Continuous · default")).toBeVisible();
    expect(within(container).getByRole("group", { name: "Chief wake ceiling" })).toHaveTextContent("20");
    expect(auditA11y(container)).toEqual([]);
  });

  it("a ceiling-31-only override reloads as a project override with Reset and saved Finite", async () => {
    const user = userEvent.setup();
    seedProject({ chiefWakeCeiling: 31 });
    const { container } = await openProject(user);
    const scopeBar = screen.getByRole("region", { name: "Settings scope" });
    expect(useCrewProfiles.getState().projects["p-app"]?.useGlobalDefaults).toBe(false);
    expect(within(scopeBar).getByText("Project override")).toBeVisible();
    expect(within(scopeBar).getByRole("button", { name: "Reset to global defaults" })).toBeVisible();
    expect(screen.queryByText("Using global defaults for Atlas")).toBeNull();
    expect(within(container).getByText("Finite · saved for Atlas")).toBeVisible();
    expect(within(container).getByRole("group", { name: "Chief wake ceiling" })).toHaveTextContent("31");
    expect(useCrewProfiles.getState().projects["p-app"]?.chiefWakeCeiling).toBe(31);
    expect(auditA11y(container)).toEqual([]);
  });

  it("Reset on a supported policy override clears it and shows the server default continuous/20 profile", async () => {
    const user = userEvent.setup();
    seedProject({ executionPolicy: { version: 1, mode: "continuous" }, chiefWakeCeiling: 31, maxParallelBots: 2 });
    await openProject(user);
    // The service's DELETE returns crew_project_profile: unconfigured() pins continuous v1 + 20 wakes.
    const serverDefault = toWireProjectProfile(buildDefaultProjectProfile("p-app", GLOBAL, "unconfigured"), GLOBAL);
    expect(serverDefault.execution_policy).toEqual({ version: 1, mode: "continuous" });
    const del = vi.spyOn(channel, "deleteProjectCrewProfile").mockResolvedValue(serverDefault);
    await user.click(screen.getByRole("button", { name: "Reset to global defaults" }));
    await waitFor(() => expect(del).toHaveBeenCalledTimes(1));
    const card = screen.getByRole("region", { name: "Execution policy & wake limit" });
    await waitFor(() => expect(within(card).getByText("Continuous · default")).toBeVisible());
    expect(within(card).queryByText("Finite is saved for this project.")).toBeNull();
    expect(within(card).getByRole("group", { name: "Chief wake ceiling" })).toHaveTextContent("20");
    expect(within(card).getByRole("radio", { name: /^Continuous/ })).toBeChecked();
    expect(within(card).getByText("Continuous is saved for Atlas only. New projects start Continuous; existing projects keep their saved policy.")).toBeVisible();
    expect(useCrewProfiles.getState().projects["p-app"]?.executionPolicy).toEqual({ version: 1, mode: "continuous" });
    expect(useCrewProfiles.getState().projects["p-app"]?.chiefWakeCeiling).toBe(20);
    expect(useCrewProfiles.getState().projects["p-app"]?.useGlobalDefaults).toBe(true);
    expect(screen.queryByRole("button", { name: "Reset to global defaults" })).toBeNull();
    expect(screen.getByText("Using global defaults for Atlas")).toBeVisible();
  });

  it("Reset on a Finite project requires CrewContinuousConfirm and keeps the project when cancelled", async () => {
    const user = userEvent.setup();
    seedProject();
    await openProject(user);
    const serverDefault = toWireProjectProfile(buildDefaultProjectProfile("p-app", GLOBAL, "unconfigured"), GLOBAL);
    const del = vi.spyOn(channel, "deleteProjectCrewProfile").mockResolvedValue(serverDefault);
    await user.click(screen.getByRole("button", { name: "Reset to global defaults" }));
    let dialog = screen.getByRole("dialog", { name: "Reset project to global defaults?" });
    expect(del).not.toHaveBeenCalled();
    expect(useCrewProfiles.getState().projects["p-app"]?.useGlobalDefaults).toBe(false);
    expect(screen.getByRole("radio", { name: /^Finite/ })).toBeChecked();
    expect(within(dialog).getByText(/roster and turn limit return to the global defaults; execution resets to Continuous with the default wake ceiling/)).toBeVisible();
    expect(dialog).not.toHaveTextContent(/saved turn limit .*kept/i);
    await user.click(within(dialog).getByRole("button", { name: "Keep project settings" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Reset project to global defaults?" })).toBeNull());
    expect(del).not.toHaveBeenCalled();
    expect(useCrewProfiles.getState().projects["p-app"]?.useGlobalDefaults).toBe(false);
    expect(screen.getByRole("radio", { name: /^Finite/ })).toBeChecked();
    await user.click(screen.getByRole("button", { name: "Reset to global defaults" }));
    dialog = screen.getByRole("dialog", { name: "Reset project to global defaults?" });
    await user.click(within(dialog).getByRole("button", { name: "Reset and turn on Continuous" }));
    await waitFor(() => expect(del).toHaveBeenCalledTimes(1));
    expect(useCrewProfiles.getState().projects["p-app"]?.useGlobalDefaults).toBe(true);
    expect(useCrewProfiles.getState().projects["p-app"]?.executionPolicy).toEqual({ version: 1, mode: "continuous" });
  });

  it("Reset on a legacy override requires confirmation and preserves legacy limits until confirmed", async () => {
    const user = userEvent.setup();
    seedLegacyProject(40);
    await openProject(user);
    expect(useCrewProfiles.getState().projects["p-app"]?.useGlobalDefaults).toBe(false);
    expect(screen.getByText("Existing project · legacy limits")).toBeVisible();
    const serverDefault = toWireProjectProfile(buildDefaultProjectProfile("p-app", GLOBAL, "unconfigured"), GLOBAL);
    const del = vi.spyOn(channel, "deleteProjectCrewProfile").mockResolvedValue(serverDefault);
    await user.click(screen.getByRole("button", { name: "Reset to global defaults" }));
    const dialog = screen.getByRole("dialog", { name: "Reset project to global defaults?" });
    expect(del).not.toHaveBeenCalled();
    expect(useCrewProfiles.getState().projects["p-app"]?.executionPolicy).toBeUndefined();
    expect(within(dialog).getByText(/roster and turn limit return to the global defaults; execution resets to Continuous with the default wake ceiling/)).toBeVisible();
    await user.click(within(dialog).getByRole("button", { name: "Keep project settings" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Reset project to global defaults?" })).toBeNull());
    expect(del).not.toHaveBeenCalled();
    expect(useCrewProfiles.getState().projects["p-app"]?.useGlobalDefaults).toBe(false);
    expect(useCrewProfiles.getState().projects["p-app"]?.executionPolicy).toBeUndefined();
    expect(screen.getByText("Existing project · legacy limits")).toBeVisible();
  });
});
