import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Project } from "../../../../api/types";
import { useModelStore } from "../../../../product/state/modelStore";
import { goToHash } from "../../../../product/state/route";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { CrewSettingsSection } from "../../autopilot/approvals/CrewSettings";
import { crewApi } from "../../autopilot/approvals/api";
import * as channel from "../../home/crewChannelApi";
import { buildDefaultProjectProfile, DEFAULT_CREW_GLOBAL, useCrewProfiles, useCrewProfileWrites } from "../../home/crewProfileStore";
import { CrewSettingsPage } from "../CrewSettingsPage";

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
  installMockFetch().reset("crew");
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

describe("Settings › Crew pages card (CrewSettingsPage)", () => {
  it("links the eight active Crew pages from the Crew pages card at both scopes, with no retired rows", async () => {
    const user = userEvent.setup();
    render(<CrewSettingsPage />);
    const card = screen.getByRole("region", { name: "Crew pages" });
    expect(within(card).getByRole("heading", { name: "Crew pages" })).toBeVisible();
    expect(within(card).getByText("Autopilot, review, escapes and lessons")).toBeVisible();
    const rows = [
      { page: "areas", title: "Autopilot by area", description: "Where each area sits now, its ceiling, and what the merge record says.", href: "#/settings/crew/areas?repo=p-app" },
      { page: "thresholds", title: "Thresholds", description: "The window, merges and reverts that let an area earn Full or drop to On.", href: "#/settings/crew/areas/thresholds?repo=p-app" },
      { page: "capacity", title: "Review capacity", description: "How many changes can wait for your review before Crew slows new starts.", href: "#/settings/crew/capacity?repo=p-app" },
      { page: "coverage", title: "Review coverage", description: "Which changes the review lanes covered, and where the gaps are.", href: "#/settings/crew/capacity/coverage?repo=p-app" },
      { page: "escapes", title: "Escapes", description: "Confirmed reverts and post-merge bugs, why they got through, and checks from them.", href: "#/settings/crew/escapes?repo=p-app" },
      { page: "possible", title: "Possible escapes", description: "Reverts and post-merge bugs waiting for you to confirm or dismiss.", href: "#/settings/crew/escapes/possible?repo=p-app" },
      { page: "escape-dashboard", title: "Escape report", description: "Merges, escapes, reverts and gaps by week, engine, area and lane.", href: "#/settings/crew/escapes/dashboard?repo=p-app" },
      { page: "lessons", title: "Lessons", description: "What Crew learned on this device from failures, escapes and your corrections.", href: "#/settings/crew/lessons?repo=p-app" },
    ];
    expect([...card.querySelectorAll<HTMLElement>(".crew-page-row")].map((row) => row.dataset.crewPage)).toEqual(rows.map((row) => row.page));
    for (const row of rows) {
      const rendered = card.querySelector<HTMLElement>(`[data-crew-page="${row.page}"]`)!;
      expect(within(rendered).getByText(row.title, { selector: "b" })).toBeVisible();
      expect(within(rendered).getByText(row.description, { selector: "small" })).toBeVisible();
      expect(within(rendered).getByRole("link", { name: `Open ${row.title}` })).toHaveAttribute("href", row.href);
    }
    expect(card.querySelector('[data-crew-page="escape-settings"]')).toBeNull();
    for (const retired of ["oracle", "oracle-report", "backtest", "estimate", "report"]) {
      expect(card.querySelector(`[data-crew-page="${retired}"]`)).toBeNull();
    }
    expect(within(card).queryByText(/Independent oracle|Reviewer backtest|Escape settings/)).toBeNull();

    await user.click(screen.getByRole("button", { name: "Applying settings for" }));
    await user.click(screen.getByRole("option", { name: "orbyn-web" }));
    for (const row of rows) {
      expect(within(card).getByRole("link", { name: `Open ${row.title}` })).toHaveAttribute("href", row.href.replace("repo=p-app", "repo=p-web"));
    }
  });

  it("uses the first git repository for area rows and the first visible project for the other Crew pages rows at All projects", () => {
    const docs = { ...makeProject("p-docs", "orbyn-docs"), is_git: false };
    useWorkspace.setState({ projects: { data: [docs, makeProject("p-web", "orbyn-web")], error: null, loading: false } });
    render(<CrewSettingsPage />);
    const card = screen.getByRole("region", { name: "Crew pages" });
    expect(within(card).getByRole("link", { name: "Open Autopilot by area" })).toHaveAttribute("href", "#/settings/crew/areas?repo=p-web");
    expect(within(card).getByRole("link", { name: "Open Thresholds" })).toHaveAttribute("href", "#/settings/crew/areas/thresholds?repo=p-web");
    for (const [title, path] of [["Review capacity", "capacity"], ["Review coverage", "capacity/coverage"], ["Escapes", "escapes"], ["Possible escapes", "escapes/possible"], ["Escape report", "escapes/dashboard"], ["Lessons", "lessons"]]) {
      expect(within(card).getByRole("link", { name: `Open ${title}` })).toHaveAttribute("href", `#/settings/crew/${path}?repo=p-docs`);
    }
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
    const link = screen.getByRole("link", { name: "Open Thresholds" });
    expect(link).toBeVisible();
    expect(alert.compareDocumentPosition(link) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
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
    await user.click(screen.getByRole("button", { name: "Turn limit per task" }));
    const option = screen.getByRole("option", { name: "60 turns" });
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
    await user.click(screen.getByRole("switch", { name: "Enable Builder" }));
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

it("opens Autopilot for a non-Git project without reading a different Git repository and restores scope on return", async () => {
  const user = userEvent.setup();
  const read = vi.spyOn(crewApi, "areas");
  useWorkspace.setState({ projects: { data: [makeProject("p-app", "app"), { ...makeProject("notes", "Notes"), is_git: false }], error: null, loading: false } });
  window.location.hash = "#/settings/crew";
  const view = render(<CrewSettingsSection />);
  await user.click(screen.getByRole("button", { name: "Applying settings for" }));
  await user.click(screen.getByRole("option", { name: "Notes" }));
  await user.click(screen.getByRole("link", { name: "Open Autopilot by area" }));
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

it("restores the chosen project on Back from a Crew page opened through the shell router", async () => {
  const user = userEvent.setup();
  window.history.replaceState(null, "", "#/settings/crew");
  const view = render(<CrewSettingsSection />);
  const scope = () => screen.getByRole("button", { name: "Applying settings for" });
  await user.click(scope());
  await user.click(screen.getByRole("option", { name: "orbyn-web" }));
  const href = screen.getByRole("link", { name: "Open Autopilot by area" }).getAttribute("href")!;
  expect(href).toBe("#/settings/crew/areas?repo=p-web");
  act(() => goToHash(href.slice(1)));
  expect(window.location.hash).toBe(href);
  view.unmount();
  render(<CrewSettingsSection />);
  window.history.back();
  await waitFor(() => expect(scope()).toHaveTextContent("orbyn-web"));
  expect(screen.getByRole("link", { name: "Open Thresholds" })).toHaveAttribute("href", "#/settings/crew/areas/thresholds?repo=p-web");
});

it.each(["missing", ""])("keeps unavailable repo=%s isolated until All projects is explicitly requested", async (repo) => {
  const user = userEvent.setup();
  window.location.hash = `#/settings/crew?repo=${repo}`;
  render(<CrewSettingsSection />);
  expect(await screen.findByRole("alert")).toHaveTextContent("This project is unavailable");
  expect(screen.queryByRole("switch", { name: "Enable Builder" })).toBeNull();
  expect(screen.queryByRole("region", { name: "Crew pages" })).toBeNull();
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
