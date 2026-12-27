import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { goToHash } from "../../../../product/state/route";
import { useWorkspace } from "../../../../product/state/workspace";
import { CrewSettingsSection } from "../../autopilot/approvals/CrewSettings";
import { crewApi } from "../../autopilot/approvals/api";
import * as channel from "../../home/crewChannelApi";
import { buildDefaultProjectProfile, DEFAULT_CREW_GLOBAL, useCrewProfiles } from "../../home/crewProfileStore";
import { CrewSettingsPage } from "../CrewSettingsPage";
import { makeProject, resetCrewSettingsTest } from "../test-support";

beforeEach(() => {
  resetCrewSettingsTest([makeProject("p-app", "orbyn-app"), makeProject("p-web", "orbyn-web")]);
});

describe("Settings › Crew operational eviction (CrewSettingsPage)", () => {
  it("omits the old Crew pages launchpad and exposes Review capacity, Use lessons, and Crew link inside Advanced", async () => {
    const user = userEvent.setup();
    render(<CrewSettingsPage />);
    expect(screen.queryByRole("region", { name: "Crew pages" })).toBeNull();
    expect(screen.queryByRole("link", { name: "Open Autopilot by area" })).toBeNull();
    expect(screen.queryByRole("link", { name: "Open Escapes" })).toBeNull();
    expect(screen.queryByRole("link", { name: "Open Escape report" })).toBeNull();

    await user.click(screen.getByRole("button", { name: "Advanced" }));
    expect(screen.getByRole("link", { name: "Configure Review capacity" })).toHaveAttribute("href", "#/settings/crew/capacity?repo=p-app");
    expect(screen.getByRole("link", { name: "Open Lessons" })).toHaveAttribute("href", "#/settings/crew/lessons?repo=p-app");
    expect(screen.getByRole("link", { name: "Open Crew" })).toHaveAttribute("href", "#/crew/team");

    await user.click(screen.getByRole("button", { name: "Applying settings for" }));
    await user.click(screen.getByRole("option", { name: "orbyn-web" }));
    await user.click(screen.getByRole("button", { name: "Advanced" }));
    const webCapacityLink = screen.getByRole("link", { name: "Configure Review capacity" });
    expect(webCapacityLink).toHaveTextContent("Configure");
    expect(webCapacityLink).toHaveAttribute("href", "#/settings/crew/capacity?repo=p-web");
    const webLessonsLink = screen.getByRole("link", { name: "View Lessons" });
    expect(webLessonsLink).toHaveTextContent("View");
    expect(webLessonsLink).toHaveAttribute("href", "#/settings/crew/lessons?repo=p-web");
    expect(screen.getByRole("link", { name: "Open Crew" })).toHaveAttribute("href", "#/crew/team?project=p-web");
  });
});

describe("Crew settings read protection", () => {
  afterEach(() => { vi.restoreAllMocks(); });

  it("withholds edits after a failed defaults read and retries before enabling writes", async () => {
    const user = userEvent.setup();
    const read = vi.spyOn(channel, "getCrewSettings").mockRejectedValueOnce(new Error("offline"));
    const write = vi.spyOn(channel, "putCrewSettings");
    render(<CrewSettingsPage />);
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Couldn’t load Crew settings for All projects");
    expect(screen.queryByRole("switch", { name: "Enable Builder" })).toBeNull();
    expect(write).not.toHaveBeenCalled();
    await user.click(within(alert).getByRole("button", { name: "Retry" }));
    const builder = await screen.findByRole("switch", { name: "Enable Builder" });
    await waitFor(() => expect(builder).toBeEnabled());
    expect(screen.getByRole("button", { name: "Applying settings for" })).toHaveFocus();
    await user.click(builder);
    await waitFor(() => expect(write).toHaveBeenCalledOnce());
    expect(read).toHaveBeenLastCalledWith(expect.any(AbortSignal), true);
  });

  it("closes an open editor before a project-list refresh can save stale settings", async () => {
    const user = userEvent.setup();
    const write = vi.spyOn(channel, "putCrewSettings");
    render(<CrewSettingsPage />);
    const advanced = () => screen.getByRole("button", { name: "Advanced" });
    await waitFor(() => expect(advanced()).toBeEnabled());
    await user.click(advanced());
    await user.click(screen.getByRole("button", { name: "Clean up bot worktrees" }));
    const option = screen.getByRole("option", { name: "Manually" });
    let rejectRead!: (error: Error) => void;
    const pending = new Promise<channel.CrewGlobalSettings>((_, reject) => { rejectRead = reject; });
    vi.spyOn(channel, "getCrewSettings").mockReturnValueOnce(pending);
    act(() => useWorkspace.setState({ projects: { data: [], error: null, loading: false } }));
    expect(advanced()).toBeDisabled();
    expect(option).not.toBeInTheDocument();
    await user.keyboard("{Enter}");
    expect(write).not.toHaveBeenCalled();
    await act(async () => { rejectRead(new Error("offline")); });
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t load Crew settings");
    expect(write).not.toHaveBeenCalled();
  });

  it("ignores a late failure from an obsolete project list", async () => {
    let rejectRead!: (error: Error) => void;
    const pending = new Promise<channel.CrewGlobalSettings>((_, reject) => { rejectRead = reject; });
    const read = vi.spyOn(channel, "getCrewSettings").mockReturnValueOnce(pending);
    render(<CrewSettingsPage />);
    await waitFor(() => expect(read).toHaveBeenCalledOnce());
    const builder = () => screen.getByRole("switch", { name: "Enable Builder" });
    expect(builder()).toBeDisabled();
    act(() => useWorkspace.setState({ projects: { data: [], error: null, loading: false } }));
    await waitFor(() => expect(builder()).toBeEnabled());
    await act(async () => { rejectRead(new Error("late failure")); });
    expect(screen.queryByRole("alert")).toBeNull();
    expect(builder()).toBeEnabled();
  });

  it("isolates a failed project read and never resets a cached override", async () => {
    const user = userEvent.setup();
    const cached = buildDefaultProjectProfile("p-app", DEFAULT_CREW_GLOBAL, "ready");
    useCrewProfiles.setState({ projects: { "p-app": { ...cached, useGlobalDefaults: false } } });
    const read = vi.spyOn(channel, "getProjectCrewProfile").mockRejectedValueOnce(new Error("offline"));
    const write = vi.spyOn(channel, "putProjectCrewProfile");
    render(<CrewSettingsPage />);
    const choose = async (name: string) => {
      await user.click(screen.getByRole("button", { name: "Applying settings for" }));
      await user.click(screen.getByRole("option", { name }));
    };
    await choose("orbyn-app");
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t load Crew settings for orbyn-app");
    expect(screen.queryByRole("button", { name: "Reset to global defaults" })).toBeNull();
    expect(screen.queryByRole("switch", { name: "Enable Builder" })).toBeNull();
    await choose("orbyn-web");
    await waitFor(() => expect(screen.getByRole("button", { name: "Save team setup" })).toBeEnabled());
    await user.click(screen.getByRole("switch", { name: "Enable Builder" }));
    await user.click(screen.getByRole("button", { name: "Save team setup" }));
    await waitFor(() => expect(write).toHaveBeenCalledOnce());
    expect(write.mock.calls[0]?.[0]).toBe("p-web");
    await choose("orbyn-app");
    await user.click(within(screen.getByRole("alert")).getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(screen.getByRole("switch", { name: "Enable Builder" })).toBeEnabled());
    expect(screen.getByRole("button", { name: "Applying settings for" })).toHaveFocus();
    expect(read).toHaveBeenLastCalledWith("p-app", expect.any(AbortSignal), true);
    expect(read.mock.calls.filter(([id]) => id === "p-web")).toHaveLength(1);
    expect(screen.queryByRole("button", { name: "Reset to global defaults" })).toBeNull();
  });
});

it("keeps #/settings/crew/areas working for a non-Git project and restores scope on return", async () => {
  const user = userEvent.setup();
  const read = vi.spyOn(crewApi, "areas");
  useWorkspace.setState({ projects: { data: [makeProject("p-app", "app"), { ...makeProject("notes", "Notes"), is_git: false }], error: null, loading: false } });
  window.location.hash = "#/settings/crew?repo=notes";
  const view = render(<CrewSettingsSection />);
  expect(screen.getByRole("button", { name: "Applying settings for" })).toHaveTextContent("Notes");
  act(() => goToHash("/settings/crew/areas?repo=notes"));
  expect(await screen.findByText("Autopilot by area needs a Git repository")).toBeVisible();
  expect(read).not.toHaveBeenCalled();
  await user.click(screen.getByRole("button", { name: "Back to Crew settings" }));
  expect(await screen.findByRole("button", { name: "Applying settings for" })).toHaveTextContent("Notes");
  const scope = () => screen.getByRole("button", { name: "Applying settings for" });
  await user.click(scope());
  await user.click(screen.getByRole("option", { name: "app" }));
  expect(window.location.hash).toBe("#/settings/crew?repo=p-app");
  view.unmount();
  render(<CrewSettingsSection />);
  expect(scope()).toHaveTextContent("app");
  await user.click(scope());
  await user.click(screen.getByRole("option", { name: "All projects" }));
  expect(window.location.hash).toBe("#/settings/crew");
  expect(scope()).toHaveTextContent("All projects");
});

it("restores the chosen project on Back from Review capacity opened through the shell router", async () => {
  const user = userEvent.setup();
  window.history.replaceState(null, "", "#/settings/crew");
  const view = render(<CrewSettingsSection />);
  const scope = () => screen.getByRole("button", { name: "Applying settings for" });
  await user.click(scope());
  await user.click(screen.getByRole("option", { name: "orbyn-web" }));
  await user.click(screen.getByRole("button", { name: "Advanced" }));
  const href = screen.getByRole("link", { name: "Configure Review capacity" }).getAttribute("href")!;
  expect(href).toBe("#/settings/crew/capacity?repo=p-web");
  act(() => goToHash(href.slice(1)));
  expect(window.location.hash).toBe(href);
  view.unmount();
  render(<CrewSettingsSection />);
  window.history.back();
  await waitFor(() => expect(scope()).toHaveTextContent("orbyn-web"));
  await user.click(screen.getByRole("button", { name: "Advanced" }));
  expect(screen.getByRole("link", { name: "Configure Review capacity" })).toHaveAttribute("href", "#/settings/crew/capacity?repo=p-web");
});

it.each(["missing", ""])("keeps unavailable repo=%s isolated until All projects is explicitly requested", async (repo) => {
  const user = userEvent.setup();
  window.location.hash = `#/settings/crew?repo=${repo}`;
  render(<CrewSettingsSection />);
  expect(await screen.findByRole("alert")).toHaveTextContent("This project is unavailable");
  expect(screen.queryByRole("switch", { name: "Enable Builder" })).toBeNull();
  expect(window.location.hash).toBe(`#/settings/crew?repo=${repo}`);
  await user.click(screen.getByRole("button", { name: "Open All projects" }));
  expect(window.location.hash).toBe("#/settings/crew");
  expect(await screen.findByRole("button", { name: "Applying settings for" })).toHaveTextContent("All projects");
  await waitFor(() => expect(screen.getByRole("switch", { name: "Enable Builder" })).toBeEnabled());
});

it("keeps the global editor hidden until the requested project loads", async () => {
  window.location.hash = "#/settings/crew?repo=p-web";
  useWorkspace.setState({ projects: { data: null, loading: true, error: null } });
  render(<CrewSettingsSection />);
  expect(await screen.findByRole("status")).toHaveTextContent("Loading project");
  expect(screen.queryByRole("switch", { name: "Enable Builder" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Open All projects" })).toBeNull();
  act(() => {
    useWorkspace.setState({ projects: { data: [makeProject("p-web", "orbyn-web")], loading: false, error: null } });
  });
  expect(await screen.findByRole("button", { name: "Applying settings for" })).toHaveTextContent("orbyn-web");
  expect(window.location.hash).toBe("#/settings/crew?repo=p-web");
});

it("preserves focus when opening/closing Add custom role and removing a custom role row", async () => {
  const user = userEvent.setup();
  render(<CrewSettingsPage />);

  await user.click(screen.getByRole("button", { name: "+ Add custom role" }));
  const bar = screen.getByRole("group", { name: "Add custom role" });
  expect(bar.contains(document.activeElement)).toBe(true);

  await user.click(within(bar).getByRole("button", { name: "Cancel" }));
  expect(screen.getByRole("button", { name: "+ Add custom role" })).toHaveFocus();

  await user.click(screen.getByRole("button", { name: "+ Add custom role" }));
  await user.click(screen.getByRole("button", { name: "Add role" }));
  expect(screen.getByRole("button", { name: "+ Add custom role" })).toHaveFocus();

  await user.click(screen.getByRole("button", { name: /^Remove / }));
  expect(document.activeElement).not.toBe(document.body);
  expect(screen.getByRole("table", { name: "Default team template" }).contains(document.activeElement)).toBe(true);
});

it("shows Skill proposal in the breadcrumb for skill-proposal routes without exposing the raw slug", async () => {
  const user = userEvent.setup();
  window.location.hash = "#/settings/crew/lessons/proposal?id=prop-1&repo=p-web";
  render(<CrewSettingsSection />);
  const nav = screen.getByRole("navigation", { name: "Crew settings navigation" });
  expect(within(nav).getByText("Skill proposal")).toBeVisible();
  expect(within(nav).queryByText("skill-proposal")).toBeNull();
  await user.click(within(nav).getByRole("link", { name: "Crew & Bots" }));
  expect(window.location.hash).toBe("#/settings/crew?repo=p-web");
});
