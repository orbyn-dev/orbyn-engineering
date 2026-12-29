import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Project } from "../../../../api/types";
import { useConnection } from "../../../../product/state/connection";
import { useModelStore } from "../../../../product/state/modelStore";
import { parseRoute } from "../../../../product/state/route";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch, setViewportWidth } from "../../../../test-support";
import { useBotSessionFocus } from "../../bot-faces";
import { CrewHome, type CrewHomeTab } from "../CrewHome";
import { useCrewProfiles } from "../crewProfileStore";

const makeProject = (id: string, name: string, is_git = true): Project => ({
  id,
  name,
  path: `/fixture/${id}`,
  trusted: true,
  is_git,
  managed: false,
  scratch: false,
  created_at: "2026-11-01T00:00:00Z",
});

afterEach(() => {
  setViewportWidth(1200);
  vi.restoreAllMocks();
});

beforeEach(() => {
  const mock = installMockFetch();
  mock.reset("crew");
  window.location.hash = "#/crew/team?project=mock-missing";
  useConnection.setState({ crewPreview: true, remote: false });
  useModelStore.setState({ byEngine: {}, loading: {}, errors: {} });
  useBotSessionFocus.getState().clear();
  useCrewProfiles.setState(useCrewProfiles.getInitialState(), true);
  useWorkspace.setState({
    projects: {
      data: [
        makeProject("p-app", "orbyn-engineering-app", true),
        makeProject("p-site", "marketing-site", true),
        makeProject("p-sdk", "vendor-sdk-with-a-rather-long-repository-name-for-layout", true),
      ],
      error: null,
      loading: false,
    },
    threads: {},
  });
});

describe("UX-613: Crew phone unavailable project recovery picker", () => {
  it.each<{
    label: string;
    tab: CrewHomeTab;
    view?: "dashboard";
    targetOption: string;
    expectedHash: string;
  }>([
    {
      label: "Team",
      tab: "team",
      targetOption: "marketing-site",
      expectedHash: "#/crew/team?project=p-site",
    },
    {
      label: "Inbox",
      tab: "inbox",
      targetOption: "marketing-site",
      expectedHash: "#/crew/inbox?project=p-site",
    },
    {
      label: "Activity",
      tab: "activity",
      targetOption: "marketing-site",
      expectedHash: "#/crew/activity?project=p-site",
    },
    {
      label: "Dashboard",
      tab: "activity",
      view: "dashboard",
      targetOption: "marketing-site",
      expectedHash: "#/crew/activity?view=dashboard&project=p-site",
    },
  ])(
    "renders a single labeled recovery picker at 420 px on $label and switches projects",
    async ({ tab, view, targetOption, expectedHash }) => {
      setViewportWidth(420);
      const user = userEvent.setup();
      render(<CrewHome initialTab={tab} initialView={view} initialProjectId="mock-missing" />);

      const panel = screen.getByRole("tabpanel");
      expect(within(panel).getByRole("status")).toHaveTextContent(
        "This project is unavailable. Choose another project to continue.",
      );
      const recoveryLabel = within(panel).getByText("Project");
      const recoveryPicker = within(panel).getByRole("button", { name: "Project" });
      expect(recoveryLabel).toHaveAttribute("for", recoveryPicker.id);
      expect(recoveryPicker).toHaveTextContent("Select a project");

      await user.click(recoveryPicker);
      const listbox = screen.getByRole("listbox", { name: "Project" });
      await user.click(within(listbox).getByRole("option", { name: targetOption }));

      expect(window.location.hash).toBe(expectedHash);
      await waitFor(() =>
        expect(screen.queryByText(/This project is unavailable/)).toBeNull(),
      );
    },
  );

  it("supports keyboard selection in the 320 px recovery picker", async () => {
    setViewportWidth(320);
    const user = userEvent.setup();
    render(<CrewHome initialTab="team" initialProjectId="mock-missing" />);

    const panel = screen.getByRole("tabpanel");
    const recoveryPicker = within(panel).getByRole("button", { name: "Project" });
    recoveryPicker.focus();
    await user.keyboard("{Enter}");

    const listbox = screen.getByRole("listbox", { name: "Project" });
    expect(listbox).toBeVisible();
    await user.keyboard("{ArrowDown}{Enter}");

    expect(window.location.hash).toBe("#/crew/team?project=p-site");
    await waitFor(() =>
      expect(screen.queryByText(/This project is unavailable/)).toBeNull(),
    );
  });

  it("preserves Inbox and Dashboard All projects selection from the 420 px recovery picker", async () => {
    setViewportWidth(420);
    const user = userEvent.setup();
    const { unmount } = render(<CrewHome initialTab="inbox" initialProjectId="mock-missing" />);

    let panel = screen.getByRole("tabpanel");
    let picker = within(panel).getByRole("button", { name: "Project" });
    expect(picker).toHaveTextContent("Select a project");
    await user.click(picker);
    await user.click(within(screen.getByRole("listbox", { name: "Project" })).getByRole("option", { name: "All projects" }));
    expect(window.location.hash).toBe("#/crew/inbox");
    await waitFor(() =>
      expect(screen.queryByText(/This project is unavailable/)).toBeNull(),
    );
    unmount();

    const dashboardView = render(<CrewHome initialTab="activity" initialView="dashboard" initialProjectId="mock-missing" />);
    panel = screen.getByRole("tabpanel");
    picker = within(panel).getByRole("button", { name: "Project" });
    expect(picker).toHaveTextContent("Select a project");
    await user.click(picker);
    await user.click(within(screen.getByRole("listbox", { name: "Project" })).getByRole("option", { name: "All projects" }));
    expect(window.location.hash).toBe("#/crew/activity?view=dashboard&project=*");
    await waitFor(() =>
      expect(screen.queryByText(/This project is unavailable/)).toBeNull(),
    );
    dashboardView.unmount();

    const parsed = parseRoute(window.location.hash);
    expect(parsed).toMatchObject({ name: "crew", tab: "activity", view: "dashboard", repo: "*" });
    if (parsed.name !== "crew") throw new Error("Expected crew route");
    setViewportWidth(421);
    render(
      <CrewHome
        key="remounted"
        initialTab="activity"
        initialView={parsed.view}
        initialProjectId={parsed.repo}
      />,
    );
    expect(screen.queryByText(/This project is unavailable/)).toBeNull();
    expect(screen.getByRole("button", { name: "Project" })).toHaveTextContent("All projects");
    const dashboard = screen.getByRole("region", { name: "Crew dashboard" });
    expect(dashboard).toBeVisible();
    expect(await within(dashboard).findByRole("button", { name: "Open marketing-site" })).toBeVisible();
  });

  it("keeps a single visible project control at 421 px without duplicating the picker in the unavailable state", () => {
    setViewportWidth(421);
    render(<CrewHome initialTab="team" initialProjectId="mock-missing" />);

    const panel = screen.getByRole("tabpanel");
    expect(within(panel).getByRole("status")).toHaveTextContent(
      "This project is unavailable. Choose another project to continue.",
    );
    expect(within(panel).queryByRole("button", { name: "Project" })).toBeNull();
    expect(screen.getAllByRole("button", { name: "Project" })).toHaveLength(1);
  });

  it("shows Select a project instead of All projects on Inbox at 421 px when project is unavailable", async () => {
    setViewportWidth(421);
    const user = userEvent.setup();
    render(<CrewHome initialTab="inbox" initialProjectId="mock-missing" />);

    const headerPicker = screen.getByRole("button", { name: "Project" });
    expect(headerPicker).toHaveTextContent("Select a project");
    await user.click(headerPicker);
    const listbox = screen.getByRole("listbox", { name: "Project" });
    expect(within(listbox).getByRole("option", { name: "All projects" })).toHaveAttribute("aria-selected", "false");

    await user.click(within(listbox).getByRole("option", { name: "All projects" }));
    expect(window.location.hash).toBe("#/crew/inbox");
    await waitFor(() =>
      expect(screen.queryByText(/This project is unavailable/)).toBeNull(),
    );
  });

  it("renders an empty state with no recovery picker when zero alternative projects exist", () => {
    setViewportWidth(420);
    useWorkspace.setState({
      projects: { data: [], error: null, loading: false },
    });
    render(<CrewHome initialTab="team" initialProjectId="mock-missing" />);

    const panel = screen.getByRole("tabpanel");
    expect(within(panel).getByRole("status")).toHaveTextContent("This project is unavailable");
    expect(within(panel).getByRole("status")).toHaveTextContent(
      "No other projects are available yet. Open a project to continue.",
    );
    expect(within(panel).queryByRole("button", { name: "Project" })).toBeNull();
    expect(screen.queryByText(/Choose another project/)).toBeNull();
  });
});
