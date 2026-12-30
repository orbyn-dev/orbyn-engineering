import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Project } from "../../../../api/types";
import type { AutopilotAreas } from "../../../../generated/AutopilotAreas";
import type { AutopilotTrust } from "../../../../generated/AutopilotTrust";
import { useConnection } from "../../../../product/state/connection";
import { useWorkspace } from "../../../../product/state/workspace";
import { setViewportWidth } from "../../../../test-support";
import { CrewHome } from "../../home/CrewHome";
import { useCrewProfiles } from "../../home/crewProfileStore";
import { auditA11y } from "../../shared/a11yAudit.test-support";
import { Dashboard } from "../Dashboard";
import { setDashboardClient } from "../contract";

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

const app = makeProject("p-app", "orbyn-engineering", true);
const planner = makeProject("p-planner", "orbyn-planner", true);
const longRepo = makeProject(
  "p-long",
  "vendor-sdk-with-a-rather-long-repository-name-without-spaces-for-phone-wrapping",
  true,
);
const notes = makeProject("p-notes", "plain-folder", false);

const rate = (merges: number, reverts: number) => ({
  merges,
  reverts,
  revert_permille: merges ? Math.round((reverts / merges) * 1000) : 0,
  counts: merges >= 10,
});

const trust = (over: Partial<AutopilotTrust> = {}): AutopilotTrust => ({
  window_days: 60,
  min_sample: 10,
  high_revert_permille: 150,
  total: rate(38, 2),
  areas: [{ name: "web/auth", rate: rate(15, 2) }],
  engines: [{ name: "claude", rate: rate(21, 1) }],
  autonomy_by_area: true,
  truncated: false,
  ...over,
});

const areas: AutopilotAreas = {
  project: "p-app",
  ceiling: "full",
  as_of: 1_762_500_000,
  enforced: true,
  total: 0,
  rows: [],
};

const historyFor = (project: string, days: number, merges: number, unaided: number, reverted: number) => ({
  project,
  days,
  as_of: 1_762_500_000,
  min_rate_sample: 10,
  min_median_sample: 5,
  merges,
  unaided,
  reverted,
  reverted_auto: reverted,
  reverted_by_person: 0,
  cycle: { median_s: 2400, p90_s: 7200 },
  weeks: [],
  engines: [],
  areas: [],
  reverts: [],
  recent: [],
  truncated: false,
});

const sent = () =>
  vi.mocked(fetch).mock.calls.map(([url, init]) => `${init?.method ?? "GET"} ${String(url)}`);

const dashboardRequests = () =>
  sent().filter((call) => call.includes("/api/crew/dashboard?"));

let catalog: Project[] = [app, planner, notes];

beforeEach(() => {
  window.localStorage.clear();
  window.location.hash = "#/crew/activity?view=dashboard";
  setDashboardClient(null);
  useConnection.setState({ crewPreview: true, remote: false });
  useCrewProfiles.setState(useCrewProfiles.getInitialState(), true);
  catalog = [app, planner, notes];
  useWorkspace.setState({
    projects: { data: catalog, error: null, loading: false },
    threads: {},
  });
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string) => {
      const url = String(input);
      const query = new URL(url, "http://x").searchParams;
      const project = query.get("project") ?? "";
      const days = Number(query.get("days") ?? 60);
      const body = url.startsWith("/api/projects")
        ? catalog
        : url.includes("/api/crew/preview")
          ? { enabled: true }
          : url.includes("/api/crew/dashboard/projects")
            ? null
            : url.includes("/api/crew/dashboard")
              ? project === "p-planner"
                ? historyFor(project, days, 20, 10, 1)
                : historyFor(project, days, 38, 27, 2)
              : url.includes("/api/crew/trust")
                ? trust()
                : url.includes("/api/crew/autopilot/areas/history")
                  ? { project, area: "", events: [], truncated: false }
                  : url.includes("/api/crew/autopilot/areas")
                    ? areas
                    : url.includes("/api/crew/autopilot/thresholds")
                      ? { window_days: 14, min_merges: 5, trip_reverts: 2, recovery_days: 7, recovery_merges: 5, proposed: true }
                      : url.includes("/api/crew/outcome-digest")
                        ? null
                        : null;
      const status =
        url.includes("/api/crew/dashboard/projects") || url.includes("/api/crew/outcome-digest") || body === null
          ? 404
          : 200;
      return new Response(body === null ? null : JSON.stringify(body), { status });
    }),
  );
});

afterEach(() => {
  setViewportWidth(1200);
  useCrewProfiles.setState(useCrewProfiles.getInitialState(), true);
  vi.restoreAllMocks();
});

describe("UX-649: Phone Crew Dashboard active project indicator", () => {
  it.each([320, 390, 420])(
    "shows the explicit project name beside Dashboard at %i px with matching accessible name, requested project, device scope, and period",
    async (width) => {
      setViewportWidth(width);
      render(
        <CrewHome initialTab="activity" initialView="dashboard" initialProjectId="p-planner" />,
      );

      const dashboard = screen.getByRole("region", { name: "Crew dashboard" });
      expect(within(dashboard).getByRole("heading", { name: "Dashboard" })).toBeVisible();

      const badge = within(dashboard).getByRole("note", { name: "Project: orbyn-planner" });
      expect(badge).toBeVisible();
      expect(badge).toHaveTextContent("orbyn-planner");
      expect(badge).toHaveAccessibleName("Project: orbyn-planner");

      expect(within(dashboard).getByText("This device only")).toBeVisible();
      const periodGroup = within(dashboard).getByRole("radiogroup", { name: "Period" });
      expect(within(periodGroup).getByRole("radio", { name: "30 days" })).toBeVisible();
      expect(within(periodGroup).getByRole("radio", { name: "60 days" })).toHaveAttribute("aria-checked", "true");
      expect(within(periodGroup).getByRole("radio", { name: "90 days" })).toBeVisible();

      await waitFor(() =>
        expect(dashboardRequests()).toEqual([
          `GET /api/crew/dashboard?project=p-planner&days=60&utc_offset_minutes=${-new Date().getTimezoneOffset()}`,
        ]),
      );
      expect(auditA11y(dashboard.querySelector<HTMLElement>(".cx-t10hd")!)).toEqual([]);
    },
  );

  it.each([320, 390, 420])(
    "shows the default Git project name beside Dashboard at %i px even when localStorage holds a different project",
    async (width) => {
      setViewportWidth(width);
      window.localStorage.setItem("orbyn.crew-dashboard", JSON.stringify({ project: "p-planner", days: 60 }));
      catalog = [notes, app, planner];
      useWorkspace.setState({ projects: { data: catalog, error: null, loading: false } });

      render(<CrewHome initialTab="activity" initialView="dashboard" />);

      const dashboard = screen.getByRole("region", { name: "Crew dashboard" });
      const badge = within(dashboard).getByRole("note", { name: "Project: orbyn-engineering" });
      expect(badge).toHaveTextContent("orbyn-engineering");
      expect(badge).toHaveAccessibleName("Project: orbyn-engineering");

      await waitFor(() =>
        expect(dashboardRequests()).toEqual([
          `GET /api/crew/dashboard?project=p-app&days=60&utc_offset_minutes=${-new Date().getTimezoneOffset()}`,
        ]),
      );
    },
  );

  it("omits the inline Dashboard project badge at 421 px where the header project picker is visible, for both explicit and default links", async () => {
    setViewportWidth(421);
    const { rerender } = render(<CrewHome initialTab="activity" initialView="dashboard" />);

    expect(screen.getByRole("button", { name: "Project" })).toHaveTextContent("orbyn-engineering");
    const dashboard = screen.getByRole("region", { name: "Crew dashboard" });
    expect(within(dashboard).queryByRole("note", { name: /^Project:/ })).toBeNull();
    await waitFor(() =>
      expect(dashboardRequests()).toContain(
        `GET /api/crew/dashboard?project=p-app&days=60&utc_offset_minutes=${-new Date().getTimezoneOffset()}`,
      ),
    );

    vi.mocked(fetch).mockClear();
    rerender(<CrewHome initialTab="activity" initialView="dashboard" initialProjectId="p-planner" />);
    expect(screen.getByRole("button", { name: "Project" })).toHaveTextContent("orbyn-planner");
    expect(within(dashboard).queryByRole("note", { name: /^Project:/ })).toBeNull();
    await waitFor(() =>
      expect(dashboardRequests()).toContain(
        `GET /api/crew/dashboard?project=p-planner&days=60&utc_offset_minutes=${-new Date().getTimezoneOffset()}`,
      ),
    );
  });

  it("updates live when media query crosses between 421 px and 420 px", async () => {
    let narrow = false;
    const listeners = new Set<() => void>();
    vi.stubGlobal("matchMedia", (query: string) => ({
      matches: query === "(max-width: 420px)" ? narrow : false,
      media: query,
      onchange: null,
      addEventListener: (_event: string, listener: () => void) => {
        if (query === "(max-width: 420px)") listeners.add(listener);
      },
      removeEventListener: (_event: string, listener: () => void) => {
        listeners.delete(listener);
      },
      addListener: () => undefined,
      removeListener: () => undefined,
      dispatchEvent: () => false,
    }));

    render(<CrewHome initialTab="activity" initialView="dashboard" initialProjectId="p-planner" />);
    const dashboard = screen.getByRole("region", { name: "Crew dashboard" });
    expect(within(dashboard).queryByRole("note", { name: /^Project:/ })).toBeNull();

    act(() => {
      narrow = true;
      for (const listener of listeners) listener();
    });
    expect(within(dashboard).getByRole("note", { name: "Project: orbyn-planner" })).toHaveTextContent(
      "orbyn-planner",
    );

    act(() => {
      narrow = false;
      for (const listener of listeners) listener();
    });
    expect(within(dashboard).queryByRole("note", { name: /^Project:/ })).toBeNull();
  });

  it("shows All projects at phone widths and updates to the opened repo when drilling in", async () => {
    setViewportWidth(390);
    const user = userEvent.setup();
    render(<CrewHome initialTab="activity" initialView="dashboard" initialProjectId="*" />);

    const dashboard = screen.getByRole("region", { name: "Crew dashboard" });
    const badge = within(dashboard).getByRole("note", { name: "Project: All projects" });
    expect(badge).toHaveTextContent("All projects");
    expect(badge).toHaveAccessibleName("Project: All projects");
    expect(within(dashboard).getByText("This device only")).toBeVisible();
    expect(within(dashboard).getByRole("radiogroup", { name: "Period" })).toBeVisible();

    const openPlanner = await within(dashboard).findByRole("button", { name: "Open orbyn-planner" });
    await user.click(openPlanner);

    await waitFor(() =>
      expect(within(dashboard).getByRole("note", { name: "Project: orbyn-planner" })).toHaveTextContent(
        "orbyn-planner",
      ),
    );
    expect(window.location.hash).toContain("project=p-planner");
  });

  it("keeps plain folder and missing project states distinct from single-project and All states on phone widths", async () => {
    setViewportWidth(390);
    const user = userEvent.setup();

    const folderView = render(
      <CrewHome initialTab="activity" initialView="dashboard" initialProjectId="p-notes" />,
    );
    expect(await screen.findByText("Dashboard needs a Git repository")).toBeVisible();
    expect(screen.getByText("plain-folder is a plain folder, so there are no Git metrics to show.")).toBeVisible();
    expect(screen.queryByRole("heading", { name: "Dashboard" })).toBeNull();
    expect(screen.queryByRole("note", { name: /^Project:/ })).toBeNull();
    expect(dashboardRequests()).toEqual([]);
    folderView.unmount();

    render(<CrewHome initialTab="activity" initialView="dashboard" initialProjectId="mock-missing" />);
    const panel = screen.getByRole("tabpanel");
    expect(within(panel).getByRole("status")).toHaveTextContent(
      "This project is unavailable. Choose another project to continue.",
    );
    expect(screen.queryByRole("region", { name: "Crew dashboard" })).toBeNull();
    expect(dashboardRequests()).toEqual([]);

    await user.click(within(panel).getByRole("button", { name: "Project" }));
    await user.click(
      within(screen.getByRole("listbox", { name: "Project" })).getByRole("option", { name: "orbyn-planner" }),
    );
    const dashboard = await screen.findByRole("region", { name: "Crew dashboard" });
    expect(within(dashboard).getByRole("note", { name: "Project: orbyn-planner" })).toHaveTextContent(
      "orbyn-planner",
    );
  });

  it("shows long unbroken repository names cleanly at 320 px without truncation or hiding time/device controls", async () => {
    setViewportWidth(320);
    catalog = [longRepo, app];
    useWorkspace.setState({ projects: { data: catalog, error: null, loading: false } });

    render(<CrewHome initialTab="activity" initialView="dashboard" initialProjectId="p-long" />);

    const dashboard = screen.getByRole("region", { name: "Crew dashboard" });
    const badge = within(dashboard).getByRole("note", {
      name: `Project: ${longRepo.name}`,
    });
    expect(badge).toHaveTextContent(longRepo.name);
    expect(badge).toHaveAccessibleName(`Project: ${longRepo.name}`);
    expect(within(dashboard).getByText("This device only")).toBeVisible();
    expect(within(dashboard).getByRole("radiogroup", { name: "Period" })).toBeVisible();

    await waitFor(() =>
      expect(dashboardRequests()).toEqual([
        `GET /api/crew/dashboard?project=p-long&days=60&utc_offset_minutes=${-new Date().getTimezoneOffset()}`,
      ]),
    );
  });

  it("keeps Dashboard standalone/desktop modes free of duplicate badges while supporting direct hideProjectMenu + showProjectName", () => {
    const { rerender } = render(
      <Dashboard sample projects={[app, planner]} hideProjectMenu showProjectName={false} />,
    );
    expect(screen.queryByRole("note", { name: /^Project:/ })).toBeNull();

    rerender(<Dashboard sample projects={[app, planner]} hideProjectMenu={false} showProjectName />);
    expect(screen.queryByRole("note", { name: /^Project:/ })).toBeNull();
    expect(screen.getByRole("button", { name: "Project: orbyn-engineering" })).toBeInTheDocument();

    rerender(<Dashboard sample projects={[app, planner]} hideProjectMenu showProjectName wanted="p-planner" />);
    expect(screen.getByRole("note", { name: "Project: orbyn-planner" })).toHaveTextContent("orbyn-planner");
  });

  it("uses theme tokens, safe wrapping, and non-clipping flexible heights in dashboard.css for themes and enlarged text", () => {
    const css = readFileSync(join(process.cwd(), "src", "features", "crew", "dashboard", "dashboard.css"), "utf8");
    expect(css).toMatch(/\.cx-dash-project\s*\{[^}]*min-width:\s*0;[^}]*max-width:\s*100%;[^}]*min-height:\s*20px;/s);
    expect(css).toMatch(/\.cx-dash-project\s*\{[^}]*var\(--color-sunken\)[^}]*var\(--color-borderStrong\)[^}]*var\(--color-text\)/s);
    expect(css).not.toMatch(/\.cx-dash-project[^{]*\{[^}]*#[0-9a-fA-F]{3,8}/s);
    expect(css).toMatch(/\.cx-dash-project-name\s*\{[^}]*overflow-wrap:\s*anywhere/s);
    expect(css).toMatch(/\.cx-dash \.cx-t10hd \.cx-rtag\s*\{[^}]*height:\s*auto;[^}]*white-space:\s*normal;/s);
    expect(css).toMatch(/\.cx-dsseg button\s*\{[^}]*min-height:\s*24px;\s*height:\s*auto;/s);
  });
});
